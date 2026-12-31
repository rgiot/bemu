// bemu: an Amstrad CPC emulator to embed in a web page.
//
//   import { Bemu } from './bemu.js';
//   const emu = await Bemu.create(document.querySelector('#cpc'), { model: '6128', crtc: 1, display: 'ctm' });
//   await emu.insertDisc('A', 'https://example.org/game.dsk');
//   emu.start();
//
// The emulation runs in a Web Worker (worker.js, engine.js) that draws in the canvas and feeds the
// sound itself; this page-side class forwards the calls and the keys. Where a worker cannot draw
// (no OffscreenCanvas), it runs in the page instead, with the same API.
//
// See README.md for the whole API.

const engineUrl = new URL('./engine.js', import.meta.url);
engineUrl.search = new URL(import.meta.url).search;
const { createCore, Engine, FRAME_MS, LocalTransport } = await import(engineUrl);

/** Identifies the audio/cache diagnostic protocol, not the exact WASM build. */
/** 'off' or 'auto' for a frameSkip value (false and true too). */
function checkedFrameSkip(value) {
    if (value === undefined) return undefined;
    if (value === 'off' || value === false) return 'off';
    if (value === 'auto' || value === true) return 'auto';
    throw new Error(`frameSkip must be 'off' or 'auto', not ${JSON.stringify(value)}`);
}

/** A configuration without its frameSkip (the machine's configuration), and that one, checked. */
function splitConfig(config = {}) {
    const { frameSkip, ...machine } = config ?? {};
    return { machine, frameSkip: checkedFrameSkip(frameSkip) };
}

export const DIAGNOSTIC_REVISION = 'audio-start-20261107';

function moduleUrl(path) {
    const url = new URL(path, import.meta.url);
    url.search = new URL(import.meta.url).search;
    return url;
}

/** Sound kept ahead of the speakers, in seconds (the engine adapts it, see engine.js). */
const AUDIO_TARGET_S = 0.06;

/** The bytes of a URL (string or URL), a Blob/File, an ArrayBuffer or a typed array. */
export async function bytesOf(source) {
    if (source instanceof Uint8Array) return source;
    if (source instanceof ArrayBuffer) return new Uint8Array(source);
    if (ArrayBuffer.isView(source)) return new Uint8Array(source.buffer, source.byteOffset, source.byteLength);
    if (typeof Blob !== 'undefined' && source instanceof Blob) return new Uint8Array(await source.arrayBuffer());
    if (typeof source === 'string' || source instanceof URL) {
        const response = await fetch(source);
        if (!response.ok) throw new Error(`${source}: HTTP ${response.status}`);
        return new Uint8Array(await response.arrayBuffer());
    }
    throw new TypeError('expected a URL, a Blob or bytes');
}

function driveNumber(drive) {
    if (drive === 0 || drive === 1) return drive;
    if (typeof drive === 'string' && /^[ab]$/i.test(drive)) return drive.toUpperCase() === 'A' ? 0 : 1;
    throw new RangeError(`drive must be 'A' or 'B', not ${drive}`);
}

/** The page's side of an engine running in a Web Worker. */
export class WorkerTransport {
    #worker;
    #pending = new Map();
    #nextId = 1;
    #state = null;
    #framePending = false;
    onEvent = () => {};
    onState = () => {};
    /** Whether the page has to send the display's refreshes (workers without requestAnimationFrame). */
    needsFrames = false;

    /** Starts a worker that draws in `canvas` (control of it moves to the worker). */
    static async create({ canvas, config, webgpu, wasmUrl }) {
        const worker = new Worker(moduleUrl('./worker.js'), { type: 'module' });
        const transport = new WorkerTransport(worker);
        try {
            const offscreen = canvas.transferControlToOffscreen();
            const { hasFrames } = await transport.#request({ type: 'init', canvas: offscreen, config, webgpu, wasmUrl }, [offscreen]);
            transport.needsFrames = !hasFrames;
            return transport;
        } catch (error) {
            worker.terminate();
            throw error;
        }
    }

    constructor(worker) {
        this.#worker = worker;
        worker.onmessage = ({ data }) => this.#receive(data);
        worker.onerror = (event) => {
            event.preventDefault?.();
            this.#failAll(new Error(event.message || 'the emulator worker failed'));
        };
        worker.onmessageerror = () => this.#failAll(new Error('the emulator worker sent an unreadable message'));
    }

    get state() { return this.#state; }

    call(method, args = [], transfer = []) {
        return this.#request({ type: 'call', method, args }, transfer);
    }

    postFrame(time) {
        if (this.#framePending) return;
        this.#framePending = true;
        this.#worker.postMessage({ type: 'frame', time });
    }

    dispose() {
        this.#failAll(new Error('the emulator was destroyed'));
        this.#worker.postMessage({ type: 'dispose' });
    }

    #request(message, transfer = []) {
        const id = this.#nextId++;
        return new Promise((resolve, reject) => {
            this.#pending.set(id, { resolve, reject });
            this.#worker.postMessage({ ...message, id }, transfer);
        });
    }

    #failAll(error) {
        for (const { reject } of this.#pending.values()) reject(error);
        this.#pending.clear();
    }

    #receive(data) {
        switch (data.type) {
            case 'frame-done':
                this.#framePending = false;
                break;
            case 'state':
                this.#state = data.state;
                this.onState(data.state);
                break;
            case 'event':
                this.onEvent(data.event, data.event === 'error' ? new Error(data.detail.message) : data.detail);
                break;
            case 'result':
            case 'failure': {
                const request = this.#pending.get(data.id);
                this.#pending.delete(data.id);
                if (data.type === 'result') request?.resolve(data.value);
                else request?.reject(new Error(data.message));
                break;
            }
        }
    }
}

export class Bemu {
    /**
     * An emulator in `target`: a canvas, or an element a canvas is added to (filling it).
     * `config`: { model, crtc, gateArray, ramKb, discInterface, driveA, driveB, brand, display, blackLevel, keyboard }.
     * `options`: { webgpu (true), worker (true), wasmUrl, audioContext, fullscreenKey ('F11', or null), autoStart (false), keep ('bemu') }.
     * `keep`: the key of the page's localStorage where the menus' preferences and windows are kept from one load
     * to the next (what `config` sets goes before them); false: nothing is kept.
     * `audioContext`: one the page made in a click or key handler, which the browser lets play:
     * the sound then starts with the emulator, without waiting for a gesture in it.
     * With `worker`, the emulation runs in a Web Worker when the browser can draw in one.
     */
    static async create(target, config = {}, options = {}) {
        // frameSkip is the engine's, not the machine's
        const { machine: machineConfig, frameSkip } = splitConfig(config);
        config = machineConfig;
        let canvas = target;
        if (!(target instanceof HTMLCanvasElement)) {
            canvas = document.createElement('canvas');
            canvas.style.width = '100%';
            canvas.style.height = '100%';
            canvas.style.display = 'block';
            target.appendChild(canvas);
        }
        if (canvas.tabIndex < 0) canvas.tabIndex = 0;
        // Keep browser scaling sharp when the physical canvas size is rounded.
        canvas.style.imageRendering = 'pixelated';
        if (!canvas.style.background) canvas.style.background = 'black';

        const canWorker = options.worker !== false && typeof Worker !== 'undefined'
            && typeof OffscreenCanvas !== 'undefined' && typeof canvas.transferControlToOffscreen === 'function';
        const canGpu = options.webgpu !== false && await Bemu.#hasWebGpu();
        // Each way fails differently (WebGPU, workers, drawing in a worker): the best that works.
        const attempts = [];
        if (canWorker && canGpu) attempts.push({ worker: true, webgpu: true });
        if (canWorker) attempts.push({ worker: true, webgpu: false });
        if (canGpu) attempts.push({ worker: false, webgpu: true });
        attempts.push({ worker: false, webgpu: false });

        let failure;
        for (const [index, attempt] of attempts.entries()) {
            if (index > 0) {
                // a canvas that was tried on can no longer be used for another context
                const fresh = canvas.cloneNode(false);
                canvas.replaceWith(fresh);
                canvas = fresh;
            }
            try {
                const size = Bemu.#measure(canvas);
                canvas.width = size[0];
                canvas.height = size[1];
                const transport = attempt.worker
                    ? await WorkerTransport.create({ canvas, config, webgpu: attempt.webgpu, wasmUrl: options.wasmUrl })
                    : await Bemu.#localTransport(canvas, config, attempt.webgpu, options.wasmUrl);
                const emu = new Bemu(canvas, transport, options, size);
                await emu.setFrameSkip(frameSkip ?? 'auto');
                await emu.#restore(frameSkip !== undefined);
                if (options.autoStart) emu.start();
                return emu;
            } catch (error) {
                failure = error;
                console.warn(`bemu: ${attempt.worker ? 'worker' : 'page'}, ${attempt.webgpu ? 'WebGPU' : 'Canvas 2D'} failed:`, error);
            }
        }
        throw failure;
    }

    static async #localTransport(canvas, config, webgpu, wasmUrl) {
        const core = await createCore(canvas, config, webgpu, wasmUrl);
        return new LocalTransport(({ emit, onTick }) => new Engine(core, { canvas, emit, onTick }));
    }

    #canvas; #transport; #options;
    #listeners = new Map();
    #handlers = [];
    /** The file input over the menu item under the pointer, and the one the user is choosing a file with. */
    #fileInput = null;
    #chosen = null;
    /** Where the emulator last said the file input goes (CSS pixels of the canvas). */
    #fileTarget = null;
    /** The Safari fallback: its button, its key listener and its input, until used or replaced. */
    #fallback = null;
    #running = false;
    #frameLoop = 0;
    #audio = null;
    #preparedAudioContext = null;
    #audioStarting = null;
    #volume = 1;
    #muted = false;
    /** Times real time: 1, more, or Infinity (as fast as possible). */
    #speed = 1;
    /** Right Alt is held. */
    #rightAlt = false;
    /** The speed the turbo key goes back to from full speed. */
    #lastSpeed = 1;
    #state;
    /** The canvas's drawing buffer in physical pixels (a worker's canvas cannot be read). */
    #size;
    #resizeObserver = null;
    #deviceSize = null;
    #pixelRatioQuery = null;
    #pixelRatioChanged = null;
    #destroyed = false;
    #displayWarningKey = '';
    #uiScale = 0;

    constructor(canvas, transport, options, size = [canvas.width, canvas.height]) {
        this.#canvas = canvas;
        this.#transport = transport;
        this.#size = size;
        this.#state = transport.state;
        this.#options = { fullscreenKey: 'F11', turboKey: null, keep: 'bemu', ...options };
        this.#preparedAudioContext = options.audioContext ?? null;
        transport.onEvent = (event, detail) => this.#onEvent(event, detail);
        transport.onState = (state) => {
            this.#state = state;
            this.#updateDisplayWarning();
            // the mouse unplugged: the pointer is given back
            if (!state?.pointerLock && typeof document !== 'undefined' && document.pointerLockElement === canvas) {
                document.exitPointerLock?.();
            }
        };

        this.#listen(canvas, 'keydown', (event) => this.#keyDown(event));
        this.#listen(canvas, 'keyup', (event) => {
            this.#send('keyEvent', event.code, event.key, false, event.ctrlKey, event.shiftKey, event.altKey, event.metaKey);
            if (this.#isCpcKey(event) || this.#rightAlt) event.preventDefault();
            if (event.code === 'AltRight') this.#rightAlt = false;
        });
        // the menus, the command palette and the debugger's windows (config `menu`)
        const pointer = (kind) => (event) => {
            this.#send('uiPointer', kind, event.offsetX, event.offsetY, event.button ?? 0,
                event.movementX ?? 0, event.movementY ?? 0);
        };
        this.#listen(canvas, 'pointermove', pointer('move'));
        this.#listen(canvas, 'pointerdown', pointer('down'));
        this.#listen(canvas, 'pointerup', pointer('up'));
        // a finger's touch is the user's gesture, which lets the sound start, only once lifted
        this.#listen(canvas, 'pointerup', () => this.#startAudio());
        // the pointer going to the file input over a menu item is still over the item
        this.#listen(canvas, 'pointerleave', (event) => {
            if (event.relatedTarget !== this.#fileInput) pointer('leave')(event);
        });
        if (typeof document !== 'undefined') {
            this.#listen(document, 'fullscreenchange', () =>
                this.#send('uiFullscreen', document.fullscreenElement === canvas));
            // a phone suspends the sound when another application comes in front
            this.#listen(document, 'visibilitychange', () => {
                if (!document.hidden && this.#running && this.#audio) this.#resumeAudio();
            });
        }
        this.#listen(canvas, 'wheel', (event) => this.#send('uiWheel', event.deltaX, event.deltaY));
        this.#listen(canvas, 'blur', () => {
            this.#rightAlt = false;
            this.#send('releaseKeys');
        });
        this.#listen(canvas, 'pointerdown', () => {
            canvas.focus();
            this.#startAudio();
            // a click on the picture locks the pointer for a CPC mouse (config `mouse`); Escape
            // gives it back (the browser's)
            if (this.#state?.pointerLock && typeof document !== 'undefined' && document.pointerLockElement !== canvas) {
                this.#transport.call('takePointerLockRequest').then((asked) => {
                    if (asked && !this.#destroyed) this.#lockPointer();
                }, () => {});
            }
        });
        if (typeof document !== 'undefined') {
            this.#listen(document, 'pointerlockchange', () =>
                this.#send('pointerLocked', document.pointerLockElement === canvas));
        }
        if (typeof window !== 'undefined') {
            // the input over a menu item is fixed to the page: it follows the canvas
            this.#listen(window, 'scroll', () => this.#placeFileInput());
            this.#listen(window, 'resize', () => this.#placeFileInput());
            const resize = () => {
                const next = this.#deviceSize ?? Bemu.#measure(canvas);
                // the menus' scale (device pixels per CSS pixel) also on the first measure and when
                // only the pixel ratio changed: the engine starts at 1, the menus half size and
                // the mouse off on a high-DPI screen
                const box = canvas.getBoundingClientRect?.();
                const scale = box?.width ? next[0] / box.width : 0;
                if (scale && scale !== this.#uiScale) {
                    this.#uiScale = scale;
                    this.#send('uiScale', scale);
                }
                if (next[0] === this.#size[0] && next[1] === this.#size[1]) return;
                this.#size = next;
                this.#send('resize', next[0], next[1]);
                this.#emit('display-size', this.displaySize);
                this.#updateDisplayWarning();
            };
            if (typeof ResizeObserver !== 'undefined') {
                this.#resizeObserver = new ResizeObserver((entries) => {
                    // the exact physical pixels of the canvas, where the browser says (the CSS size
                    // times the pixel ratio is not whole with a fractional zoom or scale)
                    const box = entries?.at(-1)?.devicePixelContentBoxSize?.[0];
                    if (box) this.#deviceSize = [Math.max(1, box.inlineSize), Math.max(1, box.blockSize)];
                    resize();
                });
                try {
                    this.#resizeObserver.observe(canvas, { box: 'device-pixel-content-box' });
                } catch {
                    this.#resizeObserver.observe(canvas);
                }
            }
            this.#listen(window, 'resize', () => {
                this.#deviceSize = null;
                resize();
            });
            if (window.matchMedia) {
                this.#pixelRatioChanged = () => {
                    this.#watchPixelRatio();
                    this.#deviceSize = null;
                    resize();
                };
                this.#watchPixelRatio();
            }
        }
        this.#displayWarningKey = JSON.stringify(this.displayWarning);
    }

    /** 'webgpu' or 'canvas2d' (raw picture only). */
    get backend() { return this.#state.backend; }
    get canvas() { return this.#canvas; }
    get running() { return this.#running; }
    /** Whether the emulation runs in a Web Worker (else in the page). */
    get threaded() { return this.#transport instanceof WorkerTransport; }
    /** Whether a CSL script is playing. */
    get cslRunning() { return this.#state.cslRunning; }
    /** Whether the frames follow the display's own refresh (50 Hz, or 100, 150 or 200). */
    get vsyncPaced() { return this.#state.refreshesPerFrame > 0; }
    /** At 50, 100, 150 or 200 Hz, how many refreshes show a CPC frame (1 to 4); else 0. */
    get refreshesPerFrame() { return this.#state.refreshesPerFrame; }
    /** Times real time: 1, another factor, or Infinity (full speed). */
    get speed() { return this.#speed; }
    /** Whether the sound plays: a browser holds it until a click, a key or a touch. */
    get audioRunning() { return this.#audio?.context.state === 'running'; }
    /** Physical canvas size; the worker's transferred canvas cannot be read from the page. */
    get displaySize() { return { width: this.#size[0], height: this.#size[1] }; }
    /** Physical size for an undistorted CTM mask, or null without a GPU renderer. */
    get ctmMinimumSize() {
        const [width, height] = this.#state.ctmMinimum;
        return width && height ? { width, height } : null;
    }
    /** A CTM scaling warning, or null when the physical canvas is large enough. */
    get displayWarning() {
        if (this.backend !== 'webgpu') return null;
        const [width, height] = this.#state.ctm;
        if (!width || (this.#size[0] >= width && this.#size[1] >= height)) return null;
        return { width: this.#size[0], height: this.#size[1], requiredWidth: width, requiredHeight: height };
    }

    /**
     * `fn(detail)` on 'screenshot' ({ name, png }), 'csl-done' (report), 'error' (Error),
     * 'audio-error' (Error), 'audio-blocked' (sound awaits a gesture), 'audio-ready',
     * 'display-warning' (see displayWarning), 'display-size', or 'stats' ({ fps, speed, audio } each second).
     */
    on(event, fn) {
        if (!this.#listeners.has(event)) this.#listeners.set(event, new Set());
        this.#listeners.get(event).add(fn);
        return this;
    }
    off(event, fn) {
        this.#listeners.get(event)?.delete(fn);
        return this;
    }

    // The calls below reach the emulator asynchronously: they return a promise, rejected when the
    // emulator refuses (a bad configuration, a disc that cannot be read...).

    /** A new machine (the discs stay in). */
    async configure(config) {
        const { machine, frameSkip } = splitConfig(config);
        if (frameSkip) await this.setFrameSkip(frameSkip);
        return this.#transport.call('configure', [machine]);
    }
    /**
     * 'off' (the default): every frame's picture is made, however slow the machine (what a video recording
     * wants). 'auto': a machine too slow for real time makes no picture for some frames (at most two in a
     * row), so that the program keeps its speed: see README.md, "A machine too slow".
     */
    async setFrameSkip(mode) { return this.#transport.call('setFrameSkip', [checkedFrameSkip(mode)]); }
    reset() { return this.#transport.call('reset'); }
    /** 'raw', 'ctm', 'cm14', 'trinitron', 'gt65', 'gt64', 'mm12' or 'atari'. */
    setDisplay(name) { return this.#transport.call('setDisplay', [name]); }

    /** How curved a CRT's glass is, times its profile's bulge: 0 (flat) to 4, 1 by default. */
    setCurvature(curvature) { return this.#transport.call('setCurvature', [curvature]); }

    /** 'symbolic' (a key types its character) or 'positional' (the CPC key at its place, for games). */
    setKeyboard(mapping) { return this.#transport.call('setKeyboard', [mapping]); }

    /**
     * How finely the machine is stepped, from now on and without restarting it: 'ga' (16 MHz: every
     * tick of the Gate Array, the reference), 'nop' (4 MHz: the Z80's clock, about three times
     * faster, the same program with a picture that may differ in the hardest effects) or 'auto'.
     */
    setPrecision(precision) { return this.#transport.call('setPrecision', [precision]); }
    /**
     * The precision the machine is stepped at: 'ga', 'nop', 'auto', 'auto, too slow', or
     * 'ga (device)' and its like where something plugged keeps the machine at 16 MHz whatever was asked.
     */
    get precision() { return this.#state.precision; }

    /**
     * A DSK image in drive 'A' or 'B', from a URL, a File/Blob or bytes: a zip, 7z or tar.gz
     * archive gives its first DSK, or the one named `entry`.
     */
    async insertDisc(drive, source, entry) {
        await this.#transport.call('insertDisc', [driveNumber(drive), await bytesOf(source), entry]);
    }
    /**
     * Changes the disc of the running machine like a person: the drive stays empty for 1.5 s of
     * emulated time (a program can see the change), then the new disc goes in.
     */
    async swapDisc(drive, source, entry) {
        await this.#transport.call('swapDisc', [driveNumber(drive), await bytesOf(source), entry]);
    }
    eject(drive) { return this.#transport.call('eject', [driveNumber(drive)]); }
    /** A CDT tape in the cassette deck (PLAY down), from a URL, a File/Blob or bytes. */
    async insertTape(source) { return this.#transport.call('insertTape', [await bytesOf(source)]); }
    ejectTape() { return this.#transport.call('ejectTape'); }
    /** The deck's keys: 'play', 'stop' or 'rewind'. */
    tapeControl(key) { return this.#transport.call('tapeControl', [key]); }
    /** { position, duration } in seconds and whether PLAY is down, or undefined without a tape. */
    get tape() { return this.#state.tape ?? undefined; }

    /**
     * A CPC+ cartridge (a .cpr, an .xpr or a .cro, or a zip holding one: the first, or the one named `entry`; the group
     * of a .cro is its first one, or `entry`: `'3'`, `'game.cro#3'` in a zip), from a
     * URL, a File/Blob or bytes. The machine must be a CPC+ (`model: '6128plus'`, '464plus' or 'gx4000');
     * it restarts to boot the cartridge.
     */
    async insertCartridge(source, entry) { await this.#transport.call('insertCartridge', [await bytesOf(source), entry]); }
    /**
     * The groups to choose from in a cartridge file: `[{ entry, title }]`, whose `entry` is for
     * `insertCartridge`. Empty when it is not a .cro that holds several of them.
     */
    async cartridgeGroups(source) {
        const lines = await this.#transport.call('cartridgeGroups', [await bytesOf(source)]);
        return lines.map((line) => {
            const [entry, title] = line.split('\t');
            return { entry, title };
        });
    }
    /** The cartridge out; the machine restarts. */
    ejectCartridge() { return this.#transport.call('ejectCartridge'); }

    /**
     * A Dandanator Mini on the expansion port: `source` is its 512 KB romset (a URL, a File/Blob or bytes). It
     * takes the place of the CPC's ROMs, so the machine restarts to boot it. The card stays plugged through
     * `reset()` and `configure()`, until `removeDandanator()`.
     */
    async insertDandanator(source) { await this.#transport.call('insertDandanator', [await bytesOf(source)]); }
    removeDandanator() { return this.#transport.call('removeDandanator'); }
    /** The Dandanator's flash (512 KB, a `Uint8Array`) with what the CPC programmed in it, or `undefined` without one. */
    dandanatorFlash() { return this.#transport.call('dandanatorFlash'); }
    /** A Nova (ethernet, 128 KB of NVRAM kept in memory) on the expansion port; it stays through `reset()`. */
    plugNova() { return this.#transport.call('plugNova'); }
    unplugNova() { return this.#transport.call('unplugNova'); }
    /**
     * An Albireo (a CH376 USB board) on the expansion port, its USB key the FAT image `source` (a URL, a
     * File/Blob or bytes): what the CPC writes stays in memory. It stays through `reset()`.
     */
    async insertAlbireo(source) { await this.#transport.call('insertAlbireo', [await bytesOf(source)]); }
    removeAlbireo() { return this.#transport.call('removeAlbireo'); }

    /**
     * An M4 board (Duke's SD / WiFi board) on the expansion port, its SD card the files kept in memory by
     * `m4PutFile` and the others. The CPC sees them with `|DIR`, `|CD`, `LOAD`, `RUN"` and the M4 tools; what
     * it saves is there to take with `m4GetFile`. The machine restarts so that the firmware finds the board's
     * ROM. The board stays plugged through `reset()` and `configure()`; its files stay after `unplugM4()`. The
     * WiFi, HTTP and the board's web page are not emulated.
     */
    plugM4() { return this.#transport.call('plugM4'); }
    unplugM4() { return this.#transport.call('unplugM4'); }
    /** `path` ('games/demo.bin') of the M4's card written with `source` (a URL, a File/Blob or bytes), its folders made. */
    async m4PutFile(path, source) { await this.#transport.call('m4PutFile', [path, await bytesOf(source)]); }
    /** The file `path` of the M4's card (a `Uint8Array`), or `undefined`. */
    m4GetFile(path) { return this.#transport.call('m4GetFile', [path]); }
    /** The folder `path` ('' is the root) of the M4's card: `[{ name, folder, size }]`, folders first, or `undefined` if it is not a folder. */
    m4List(path = '') { return this.#transport.call('m4List', [path]); }
    /** A file, or a folder and what is in it, taken from the M4's card; resolves with whether there was one. */
    m4Remove(path) { return this.#transport.call('m4Remove', [path]); }
    /** A folder (and the ones above it) made on the M4's card. */
    m4MakeDir(path) { return this.#transport.call('m4MakeDir', [path]); }

    /**
     * Records what the CPC writes to the cassette port (`SAVE`, `SAVE"X",B`...), until `stopTapeRecording()`,
     * which resolves with the CDT file (a `Uint8Array`), or `undefined` when nothing was being recorded.
     * The recording goes on through `reset()` and `configure()`, as the tape does.
     */
    startTapeRecording() { return this.#transport.call('startTapeRecording'); }
    stopTapeRecording() { return this.#transport.call('stopTapeRecording'); }
    /**
     * What a DMP2000 printer (configuration `dmp2000: true`) printed, as files: `[{ name, data }]` with
     * `prefix.txt`, `prefix.prn` (the bytes sent) and `prefix_001.png`... (the sheets with ink), or
     * `undefined` without a printer. `prefix` is 'printout' by default. A `reset()` or `configure()` makes a new
     * printer with a blank paper: take the printout first.
     */
    printout(prefix = 'printout') { return this.#transport.call('printout', [prefix]); }

    /**
     * An upper ROM (a 16 KB image) in `slot` (0 to 255), from a URL, a File/Blob or bytes. The machine does not
     * reset: the firmware finds the ROM at its next `reset()`, and it stays in until `removeRom`.
     */
    async insertRom(slot, source) { await this.#transport.call('insertRom', [slot, await bytesOf(source)]); }
    /** Empty the upper ROM `slot`. */
    removeRom(slot) { return this.#transport.call('removeRom', [slot]); }

    /** An SNA snapshot, from a URL, a File/Blob or bytes. */
    async loadSnapshot(source) { await this.#transport.call('loadSnapshot', [await bytesOf(source)]); }
    /** A file a CSL script names (disk_insert, snapshot_load, csl_load). */
    async addFile(name, source) { await this.#transport.call('addFile', [name, await bytesOf(source)]); }

    /**
     * Play a CSL script live: `script` is its text (several lines), a URL, a File/Blob or bytes;
     * `files` maps the names it uses to URLs/Files/bytes. 'screenshot' events follow, then
     * 'csl-done'. The emulator is started. With `screenshots: false` none is taken: a computer that
     * does not keep up may then leave out the picture of some frames (the `frameSkip` option).
     */
    async runCsl(script, { files = {}, screenshots = true } = {}) {
        for (const [name, source] of Object.entries(files)) await this.addFile(name, source);
        const text = typeof script === 'string' && script.includes('\n')
            ? script
            : new TextDecoder().decode(await bytesOf(script));
        await this.#transport.call('runCsl', [text, screenshots]);
        this.#setRunning(true);
    }
    stopCsl() { return this.#transport.call('stopCsl'); }

    /**
     * How fast the emulation runs: 1 (real time, the default), another factor (2: twice as
     * fast...), or 'max' / Infinity (as fast as the computer can, the picture shown at the
     * display's rate). The sound only plays at real time. The `turboKey` option names a key that toggles full speed.
     */
    setSpeed(speed) {
        const value = speed === 'max' ? Infinity : Number(speed);
        if (!(value > 0)) throw new RangeError(`speed must be a positive number or 'max', not ${speed}`);
        this.#speed = value;
        return this.#transport.call('setSpeed', [value]);
    }

    /** Type `text` on the CPC's keyboard (\n is RETURN), as if typed: a paste. */
    typeText(text) { return this.#transport.call('typeText', [String(text)]); }

    /** While paused: one more frame, shown. */
    stepFrame() {
        if (this.#running) return Promise.resolve();
        return this.#transport.call('stepFrame');
    }

    /** The last frame as a PNG file (a Promise of a Uint8Array, the monitor's 768x272 picture), or undefined. */
    screenshot() { return this.#transport.call('screenshot'); }

    /** The DSK image in drive 'A' or 'B' with what the CPC wrote on it (a Promise of a Uint8Array), or undefined. */
    getDisc(drive) { return this.#transport.call('getDisc', [driveNumber(drive)]); }
    /**
     * The LEDs of the drives A and B, 0 (dark) to 1, as on the machine: lit while the disc controller
     * selects the drive, the motor on or off. Drive A's glimmers at rest; B's is dark without a disc.
     */
    get driveLeds() { return this.#state.driveLeds; }
    /** Whether the drive motor runs (the drive is being accessed). */
    get driveActive() { return this.#state.driveActive; }
    /** How many disc transfers began so far (wrapping): the drive light flashes when it changes. */
    get driveTransfers() { return this.#state.driveTransfers; }
    /** Press (down true) or release a key of the CPC by its KeyboardEvent `code` and `key`, as a virtual keyboard does. */
    pressKey(code, key, down) {
        if (down) this.#send('keyDown', code, key, false);
        else this.#send('keyUp', code);
    }

    /** The machine's state as an SNA snapshot file (a Promise of a Uint8Array, version 3), for loadSnapshot later. */
    saveSnapshot() { return this.#transport.call('saveSnapshot'); }

    /**
     * The debug API, in the page: `method`, `path` (`'/api/z80'`), the query (`'a=1&b=2'`) and
     * the body (bytes, or text), answered as bemu's desktop HTTP server answers them:
     * `{ status, contentType, body: Uint8Array, headers }`. What lets a debugger (cpclib-dap)
     * drive an emulator in a page as it drives a window.
     */
    api(method, path, query = '', body = new Uint8Array()) {
        const bytes = typeof body === 'string' ? new TextEncoder().encode(body) : body;
        return this.#transport.call('api', [method, path, query, bytes]);
    }

    /** The debug events since the previous call, as `/api/events` streams them (`event: NAME\ndata: JSON\n\n`). */
    debugEvents() { return this.#transport.call('debugEvents'); }

    start() {
        if (this.#destroyed) return;
        this.#setRunning(true);
    }
    pause() {
        this.#setRunning(false);
    }

    /** The emulator alone on the screen (the browser's Fullscreen API). */
    async fullscreen() {
        if (document.fullscreenElement === this.#canvas) await document.exitFullscreen();
        else await this.#canvas.requestFullscreen();
        this.#canvas.focus();
    }

    /**
     * Start the sound now, from a click or key handler of the page (browsers only allow it after
     * one), rather than at the first click or key in the emulator.
     */
    enableAudio() { return this.#startAudio(); }

    /**
     * 0 (silent) to 1. Sound starts with the first click or key in the emulator, or when it starts
     * running if the page gave it an `audioContext`.
     */
    setVolume(volume) {
        this.#volume = Math.max(0, Math.min(1, volume));
        this.#applyVolume();
        this.#send('uiVolume', this.#volume, this.#muted);
    }
    /** Silence the sound, or bring it back at its volume. */
    setMuted(muted) {
        this.#muted = Boolean(muted);
        this.#applyVolume();
        this.#send('uiVolume', this.#volume, this.#muted);
    }
    get muted() { return this.#muted; }

    destroy() {
        if (this.#destroyed) return;
        this.pause();
        this.#destroyed = true;
        for (const [target, type, fn] of this.#handlers) target.removeEventListener(type, fn);
        this.#handlers = [];
        this.#fileInput?.remove();
        this.#chosen?.remove();
        this.#fallback?.close();
        this.#resizeObserver?.disconnect();
        this.#pixelRatioQuery?.removeEventListener('change', this.#pixelRatioChanged);
        this.#audio?.context.close();
        this.#audio = null;
        this.#preparedAudioContext?.close();
        this.#preparedAudioContext = null;
        this.#listeners.clear();
        this.#transport.dispose();
    }

    // ---------------------------------------------------------------- internals

    static async #hasWebGpu() {
        try {
            // a software adapter cannot draw the CRT shader at 50 Hz: Canvas 2D does better
            const adapter = await navigator.gpu?.requestAdapter();
            if (adapter) return !adapter.isFallbackAdapter;
        } catch {
            // no WebGPU
        }
        // no WebGPU (Firefox on Linux): the same shaders run on WebGL 2
        try {
            return Boolean(document.createElement('canvas').getContext('webgl2'));
        } catch {
            return false;
        }
    }

    /** The canvas's drawing buffer for its size on the screen: physical pixels. */
    static #measure(canvas) {
        const ratio = window.devicePixelRatio || 1;
        const box = canvas.getBoundingClientRect?.();
        return [
            Math.max(1, Math.round((box?.width || canvas.clientWidth || 768) * ratio)),
            Math.max(1, Math.round((box?.height || canvas.clientHeight || 544) * ratio))
        ];
    }

    #watchPixelRatio() {
        this.#pixelRatioQuery?.removeEventListener('change', this.#pixelRatioChanged);
        this.#pixelRatioQuery = window.matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`);
        this.#pixelRatioQuery.addEventListener('change', this.#pixelRatioChanged);
    }

    #listen(target, type, fn) {
        target.addEventListener(type, fn);
        this.#handlers.push([target, type, fn]);
    }

    #emit(event, detail) {
        for (const fn of this.#listeners.get(event) ?? []) {
            try { fn(detail); } catch (error) { console.error(error); }
        }
    }

    #onEvent(event, detail) {
        if (event === 'ui-request') this.#uiRequest(detail);
        if (event === 'error') {
            // the engine stopped itself
            this.#setRunning(false, false);
            if (!this.#listeners.get('error')?.size) console.error(detail);
        }
        this.#emit(event, detail);
    }

    /**
     * A transparent file input over the menu item that opens a file chooser (`target`, in CSS pixels
     * of the canvas; `null`: none). A browser opens the chooser only from the user's own click, and
     * Safari not from a menu drawn by the worker: the click lands on a real input. The pointer is
     * forwarded to the menus meanwhile, which see it over their item.
     */
    #showFileTarget(target) {
        if (typeof document === 'undefined') return;
        if (!target) {
            this.#dropFileInput();
            return;
        }
        let input = this.#fileInput;
        if (!input || input.dataset.id !== target.id) {
            this.#dropFileInput();
            input = document.createElement('input');
            input.type = 'file';
            input.dataset.id = target.id;
            input.accept = target.accept;
            input.title = '';
            input.style.cssText = 'position:fixed;opacity:0;cursor:pointer;z-index:2147483647;font-size:0';
            const canvas = this.#canvas;
            const forward = (kind) => (event) => {
                const box = canvas.getBoundingClientRect();
                this.#send('uiPointer', kind, event.clientX - box.left, event.clientY - box.top, event.button ?? 0);
            };
            input.addEventListener('pointermove', forward('move'));
            input.addEventListener('pointerup', forward('up'));
            // the menus run the command and then ask the page for the file: it is this one's
            const choose = () => {
                this.#chosen?.remove();
                this.#chosen = { id: target.id, time: Date.now(), activated: false, remove: () => input.remove() };
                this.#fileInput = null;
            };
            input.addEventListener('pointerdown', (event) => {
                // as the canvas does: the first gesture starts the sound, the focus is the emulator's
                this.#startAudio();
                // only the primary button opens a chooser (a right click makes a menu of the browser's)
                if (event.button === 0) choose();
                forward('down')(event);
            });
            input.addEventListener('wheel', (event) => this.#send('uiWheel', event.deltaX, event.deltaY));
            // a press released elsewhere has no click: the input parked for it goes
            input.addEventListener('pointerup', () => {
                const chosen = this.#chosen;
                setTimeout(() => {
                    if (this.#destroyed || this.#chosen !== chosen || !chosen || chosen.activated) return;
                    chosen.remove();
                    this.#chosen = null;
                }, 1500);
            });
            // the keys go to the menus as they did before the input had the focus; Enter is the
            // browser's too, which opens the chooser (the others, Space too, would)
            const modifiers = (event) => [event.ctrlKey, event.shiftKey, event.altKey, event.metaKey];
            input.addEventListener('keydown', (event) => {
                if (event.key === 'Enter') {
                    // the browser opens the chooser from this key: not prevented, nor repeated
                    if (!event.repeat) choose();
                    this.#send('keyEvent', event.code, event.key, true, ...modifiers(event));
                } else {
                    // as the canvas does (the turbo and fullscreen keys, the shortcuts, the
                    // keys of the CPC kept from the page); Space is a CPC key: it opens nothing
                    this.#keyDown(event);
                }
            });
            input.addEventListener('keyup', (event) => {
                this.#send('keyEvent', event.code, event.key, false, ...modifiers(event));
                if (event.key !== 'Enter' && this.#isCpcKey(event)) event.preventDefault();
            });
            // while the chooser is open the input no longer covers the item
            input.addEventListener('click', () => {
                input.style.pointerEvents = 'none';
                if (this.#chosen?.id === target.id) this.#chosen.activated = true;
                // a chooser closed without a choice (no `cancel` event on some browsers): the page's
                // window has the focus back
                window.addEventListener('focus', () => setTimeout(() => {
                    if (!input.isConnected || input.files?.length) return;
                    input.remove();
                    canvas.focus();
                    if (this.#chosen?.id === target.id) this.#chosen = null;
                }, 500), { once: true });
            });
            input.addEventListener('pointerleave', (event) => {
                if (event.relatedTarget !== canvas) forward('leave')(event);
            });
            input.addEventListener('change', async () => {
                const file = input.files?.[0];
                input.remove();
                canvas.focus();
                if (this.#chosen?.id === target.id) this.#chosen = null;
                if (!file) return;
                const bytes = new Uint8Array(await file.arrayBuffer());
                this.#transport.call('answerFile', [target.id, file.name, bytes], [bytes.buffer])
                    .catch((error) => this.#emit('error', error));
            });
            input.addEventListener('cancel', () => {
                input.remove();
                canvas.focus();
                if (this.#chosen?.id === target.id) this.#chosen = null;
            });
            document.body.append(input);
            this.#fileInput = input;
        }
        this.#fileTarget = target;
        this.#placeFileInput();
        // the palette's row chosen by the keyboard: the keys are the input's now, Enter opens the chooser
        if (target.keyboard && document.activeElement !== input) input.focus({ preventScroll: true });
    }

    /** The input over the item, where the canvas is now. */
    #placeFileInput() {
        const input = this.#fileInput;
        const target = this.#fileTarget;
        if (!input || !target) return;
        const box = this.#canvas.getBoundingClientRect();
        input.style.left = `${box.left + target.x}px`;
        input.style.top = `${box.top + target.y}px`;
        input.style.width = `${Math.max(target.width, 1)}px`;
        input.style.height = `${Math.max(target.height, 1)}px`;
    }

    /** The file input over a menu item is not wanted any more: the keys go back to the canvas. */
    #dropFileInput() {
        this.#fileTarget = null;
        const input = this.#fileInput;
        this.#fileInput = null;
        if (!input) return;
        const focused = document.activeElement === input;
        input.remove();
        if (focused) this.#canvas.focus();
    }

    /** Where the preferences are kept: none when the page wants none, or the browser refuses it. */
    #store() {
        if (!this.#options.keep) return null;
        try { return globalThis.localStorage ?? null; } catch { return null; }
    }

    /** The menus back to the preferences and the windows of the last load. */
    async #restore(frameSkipGiven) {
        const store = this.#store();
        if (!store) return;
        let text = '';
        try { text = store.getItem(this.#options.keep) ?? ''; } catch { /* as if nothing was kept */ }
        await this.#transport.call('uiRestore', [text, frameSkipGiven]);
    }

    /** What the menus ask the page: a file to pick, one to save, the volume, fullscreen. */
    #uiRequest(request) {
        switch (request?.type) {
            case 'running':
                this.#setRunning(true, false);
                break;
            case 'fileTarget':
                this.#showFileTarget(request.target);
                break;
            case 'pickFile': {
                if (typeof document === 'undefined') return;
                // the user clicked the file input over the menu item: it has the dialog
                if (this.#chosen?.id === request.id && Date.now() - this.#chosen.time < 10_000) {
                    // unless the browser did not open the chooser after all (a key it did not take)
                    const chosen = this.#chosen;
                    setTimeout(() => {
                        if (this.#destroyed || chosen.activated || this.#chosen !== chosen) return;
                        chosen.remove();
                        this.#chosen = null;
                        this.#canvas.focus();
                        this.#uiRequest(request);
                    }, 1000);
                    break;
                }
                this.#fallback?.close();
                const input = document.createElement('input');
                input.type = 'file';
                input.style.display = 'none';
                if (request.accept) input.accept = request.accept;
                const done = () => input.remove();
                input.addEventListener('change', async () => {
                    const file = input.files?.[0];
                    done();
                    if (!file) return;
                    const bytes = new Uint8Array(await file.arrayBuffer());
                    this.#transport.call('answerFile', [request.id, file.name, bytes], [bytes.buffer])
                        .catch((error) => this.#emit('error', error));
                });
                input.addEventListener('cancel', done);
                // Safari opens a chooser only from the click handler of the user's own gesture, in the
                // DOM: the menu's click went to the worker, so the request comes too late. There the
                // page asks for a click of its own; the other browsers open it at once.
                document.body.append(input);
                const safari = /^((?!chrome|chromium|android).)*safari/i.test(navigator.userAgent ?? '');
                if (!safari) {
                    input.click();
                    break;
                }
                const button = document.createElement('button');
                button.type = 'button';
                button.textContent = 'Choose a file…';
                button.style.cssText = 'position:fixed;left:50%;top:50%;transform:translate(-50%,-50%);'
                    + 'z-index:2147483647;padding:12px 24px;font:600 16px system-ui,sans-serif;'
                    + 'border:0;border-radius:8px;background:#fff;color:#000;box-shadow:0 4px 24px #000a;cursor:pointer';
                const close = () => {
                    button.remove();
                    document.removeEventListener('keydown', onKey, true);
                    done();
                    if (this.#fallback?.close === close) this.#fallback = null;
                };
                const onKey = (event) => { if (event.key === 'Escape') close(); };
                button.addEventListener('click', () => {
                    input.click();
                    button.remove();
                    document.removeEventListener('keydown', onKey, true);
                    if (this.#fallback?.close === close) this.#fallback = null;
                });
                this.#fallback = { close };
                document.addEventListener('keydown', onKey, true);
                document.body.append(button);
                button.focus();
                break;
            }
            case 'download': {
                if (typeof document === 'undefined') return;
                const url = URL.createObjectURL(new Blob([request.data]));
                const link = document.createElement('a');
                link.href = url;
                link.download = request.name;
                link.click();
                setTimeout(() => URL.revokeObjectURL(url), 10_000);
                break;
            }
            case 'volume':
                this.setVolume(request.volume);
                this.setMuted(request.muted);
                break;
            case 'fullscreen':
                if ((document.fullscreenElement === this.#canvas) !== Boolean(request.on)) {
                    this.fullscreen().catch(() => {});
                }
                break;
            case 'paste':
                // the page has the clipboard (the worker does not); reading it may ask permission
                navigator.clipboard?.readText()
                    .then((text) => text && this.typeText(text))
                    .catch((error) => this.#emit('error', error));
                break;
            case 'copyText':
                navigator.clipboard?.writeText(request.text)
                    .catch((error) => this.#emit('error', error));
                break;
            case 'readClipboard':
                // for a field of the interface (Ctrl+V while it has the keyboard)
                navigator.clipboard?.readText()
                    .then((text) => text && this.#transport.call('uiPaste', [text]))
                    .catch((error) => this.#emit('error', error));
                break;
            case 'cursor':
                if (this.#canvas) this.#canvas.style.cursor = request.css;
                break;
            case 'copyImage':
                if (typeof ClipboardItem !== 'undefined' && navigator.clipboard?.write) {
                    navigator.clipboard
                        .write([new ClipboardItem({ 'image/png': new Blob([request.data], { type: 'image/png' }) })])
                        .catch((error) => this.#emit('error', error));
                }
                break;
            case 'openUrl':
                window.open(request.url, '_blank', 'noopener');
                break;
            case 'keep':
                try { this.#store()?.setItem(this.#options.keep, request.text); } catch { /* full, or refused */ }
                break;
            case 'speed':
                this.#speed = request.value === null ? Infinity : request.value;
                break;
        }
    }

    /** A call whose outcome only matters when it fails: input, resizing. */
    /** The pointer locked to the canvas, raw (unaccelerated) moves where the browser has them. */
    #lockPointer() {
        const canvas = this.#canvas;
        if (!canvas.requestPointerLock) return;
        let request;
        try {
            request = canvas.requestPointerLock({ unadjustedMovement: true });
        } catch {
            request = canvas.requestPointerLock();
        }
        // a browser without raw moves refuses the option: locked without it
        request?.catch?.(() => canvas.requestPointerLock()?.catch?.(() => {}));
    }

    #send(method, ...args) {
        this.#transport.call(method, args).catch((error) => {
            if (this.#destroyed) return;
            this.#emit('error', error);
            if (!this.#listeners.get('error')?.size) console.error(error);
        });
    }

    #setRunning(running, tellEngine = true) {
        if (running === this.#running && tellEngine) {
            // the engine may have stopped itself since: ask again
            if (!running) return;
        }
        this.#running = running;
        if (tellEngine) this.#send(running ? 'start' : 'pause');
        // an `audioContext` the page made in a gesture may play already: no need to wait for one
        if (running && !this.#audio && this.#preparedAudioContext) this.#startAudio();
        if (this.#audio) {
            const change = running ? this.#audio.context.resume() : this.#audio.context.suspend();
            change.catch((error) => this.#audioStateError(error));
        }
        this.#driveFrames();
    }

    #audioStateError(error) {
        if (this.#destroyed) return;
        console.warn('bemu: cannot change audio state', error);
        this.#emit('audio-error', error);
    }

    /** Workers without requestAnimationFrame get the display's refreshes from the page. */
    #driveFrames() {
        cancelAnimationFrame(this.#frameLoop);
        if (!this.#running || !this.#transport.needsFrames) return;
        const loop = (time) => {
            this.#transport.postFrame(time);
            this.#frameLoop = requestAnimationFrame(loop);
        };
        this.#frameLoop = requestAnimationFrame(loop);
    }

    #updateDisplayWarning() {
        const warning = this.displayWarning;
        const key = JSON.stringify(warning);
        if (key !== this.#displayWarningKey) {
            this.#displayWarningKey = key;
            this.#emit('display-warning', warning);
        }
    }

    #isCpcKey(event) {
        return !event.ctrlKey && !event.metaKey && !/^F1[12]$/.test(event.key);
    }

    #keyDown(event) {
        this.#startAudio();
        if (!this.#rightAlt && this.#options.fullscreenKey && event.key === this.#options.fullscreenKey) {
            event.preventDefault();
            if (!event.repeat) this.fullscreen();
            return;
        }
        if (!this.#rightAlt && this.#options.turboKey && event.key === this.#options.turboKey) {
            event.preventDefault();
            if (!event.repeat) {
                if (this.#speed === Infinity) this.setSpeed(this.#lastSpeed);
                else {
                    this.#lastSpeed = this.#speed;
                    this.setSpeed(Infinity);
                }
            }
            return;
        }
        this.#send('keyEvent', event.code, event.key, true, event.ctrlKey, event.shiftKey, event.altKey, event.metaKey);
        // the page does not scroll or move the focus on the CPC's keys, nor does the browser take
        // what is pressed with right Alt, the shortcuts' modifier
        if (event.code === 'AltRight') this.#rightAlt = true;
        if (this.#isCpcKey(event) || this.#rightAlt) event.preventDefault();
    }

    /** The sound suspended, or interrupted (by the system: a call, another application). */
    #resumeAudio() {
        const { context } = this.#audio;
        if (context.state !== 'running' && context.state !== 'closed') {
            context.resume().catch((error) => this.#audioStateError(error));
        }
    }

    async #startAudio() {
        if (this.#destroyed) return;
        if (this.#audio) {
            this.#resumeAudio();
            if (this.#audio.context.state === 'running') this.#attachAudio();
            return;
        }
        if (this.#audioStarting) return this.#audioStarting;
        this.#audioStarting = (async () => {
            let context;
            try {
                context = this.#preparedAudioContext;
                this.#preparedAudioContext = null;
                if (!context) {
                    if (typeof AudioContext === 'undefined') throw new Error('Web Audio is not available in this browser.');
                    // 192kHz, as every bemu frontend; a browser that refuses it gets its own rate
                    try {
                        context = new AudioContext({ latencyHint: 'interactive', sampleRate: 192000 });
                    } catch {
                        context = new AudioContext({ latencyHint: 'interactive' });
                    }
                }
                if (!context.audioWorklet) {
                    throw new Error('AudioWorklet is unavailable. Serve this page over HTTPS or use localhost, and check browser support.');
                }
                await context.audioWorklet.addModule(moduleUrl('./audio-worklet.js'));
                if (this.#destroyed) {
                    await context.close();
                    return;
                }
                const node = new AudioWorkletNode(context, 'bemu-audio', {
                    outputChannelCount: [2],
                    processorOptions: { target: AUDIO_TARGET_S }
                });
                const gain = new GainNode(context, { gain: this.#muted ? 0 : this.#volume });
                node.connect(gain).connect(context.destination);
                if (this.#destroyed) {
                    await context.close();
                    return;
                }
                this.#audio = { context, node, gain, attaching: false, attached: false };
                // A suspended worklet cannot report its queue. Attaching it too early would
                // leave the entire emulator waiting on a sound clock that is not running.
                this.#listen(context, 'statechange', () => {
                    if (context.state === 'running') {
                        if (this.#audio?.attached) this.#emit('audio-ready');
                        else this.#attachAudio();
                    }
                    else if (context.state === 'suspended' && this.#running) this.#emit('audio-blocked');
                });
                if (context.state === 'running') this.#attachAudio();
                else if (context.state === 'suspended') {
                    this.#emit('audio-blocked');
                    if (this.#running) context.resume().catch((error) => this.#audioStateError(error));
                }
            } catch (error) {
                if (context && !this.#audio && context.state !== 'closed') {
                    try { await context.close(); } catch (closeError) { console.warn('bemu: cannot close audio context', closeError); }
                }
                if (!this.#destroyed) {
                    console.warn('bemu: no sound', error);
                    this.#emit('audio-error', error);
                }
            }
        })().finally(() => { this.#audioStarting = null; });
        return this.#audioStarting;
    }

    #attachAudio() {
        const audio = this.#audio;
        if (!audio || audio.attaching || this.#destroyed) return;
        audio.attaching = true;
        const channel = new MessageChannel();
        audio.node.port.postMessage({ feed: channel.port1 }, [channel.port1]);
        this.#transport.call('attachAudio', [channel.port2, audio.context.sampleRate], [channel.port2])
            .then(() => {
                audio.attached = true;
                if (!this.#destroyed && audio.context.state === 'running') this.#emit('audio-ready');
            })
            .catch((error) => {
                if (this.#destroyed) return;
                audio.attaching = false;
                channel.port2.close();
                console.warn('bemu: no sound', error);
                this.#emit('audio-error', error);
            });
    }

    #applyVolume() {
        if (this.#audio) this.#audio.gain.gain.value = this.#muted ? 0 : this.#volume;
    }
}

export { FRAME_MS };
