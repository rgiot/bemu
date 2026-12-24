// Tab 4: the validation content. An item picked is run on the machine it needs: a CSL script of
// its own, or one made here (the disc inserted once BASIC is up, its program run).
import { mountEmulator, currentEmulator, unlockAudio } from '../app.js';

let catalog = null;

/** The catalog of `catalog.json`, loaded once. */
async function loadCatalog() {
  catalog ??= fetch('catalog.json').then((response) => {
    if (!response.ok) throw new Error(`catalog.json: ${response.status}`);
    return response.json();
  });
  return catalog;
}

/** A path of the repository, as a URL of the site (it keeps the repository's layout). */
const url = (path) => path.split('/').map(encodeURIComponent).join('/');

/** `path` without the folder `dir`, as a CSL script names it (else its last part). */
function nameFor(path, dir) {
  return dir && path.startsWith(`${dir}/`) ? path.slice(dir.length + 1) : path.split('/').pop();
}

/** Text for a CSL `key_output`: a new line is its RETURN (the catalog's texts have no quote). */
const cslString = (text) => text.replaceAll('\n', '\\(RET)');

/**
 * The script that starts `item`: its own CSL (with `{crtc}` replaced), or one made for a disc,
 * a tape, a snapshot or a cartridge.
 */
async function scriptOf(item, crtc) {
  const start = item.start;
  if (start.kind === 'csl') {
    const path = start.csl.replaceAll('{crtc}', String(crtc));
    const response = await fetch(url(path));
    if (!response.ok) throw new Error(`${path}: ${response.status}`);
    // one script alone: a script that chains to the next one (Shaker, CRTC after CRTC) stops here;
    // its screenshots (what the regression tests compare) are not taken: the picture is there to see
    const text = (await response.text())
      .replace(/^\s*csl_load\b.*$/gim, '')
      .replace(/^\s*screenshot(_name)?\b.*$/gim, '');
    return { text, dir: path.split('/').slice(0, -1).join('/') };
  }
  // a script of our own: BASIC first (a few seconds of the firmware's start), then the media
  const lines = ['csl_version 1.4', 'reset', `wait ${start.boot ?? 3000000}`];
  if (start.kind === 'disc') {
    lines.push(`disk_insert '${nameFor(start.disc)}${start.entry ? `#${start.entry}` : ''}'`);
    if (start.discB) lines.push(`disk_insert B '${nameFor(start.discB)}'`);
  } else if (start.kind === 'tape') {
    lines.push(`tape_insert '${nameFor(start.tape)}'`, 'tape_play');
  } else if (start.kind === 'snapshot') {
    lines.push(`snapshot_load '${nameFor(start.snapshot)}'`);
  }
  if (start.type) {
    lines.push('key_delay 70000 70000 400000', `key_output '${cslString(start.type)}'`);
  }
  return { text: `${lines.join('\n')}\n`, dir: '' };
}

/** What keeps the note on the precision up to date while the tab is shown. */
let noteTimer;

export async function enter(panel) {
  const select = panel.querySelector('#validation-item');
  const crtcLabel = panel.querySelector('#validation-crtc-label');
  const crtcSelect = panel.querySelector('#validation-crtc');
  const info = panel.querySelector('#validation-info');
  const status = panel.querySelector('#validation-status');
  const display = panel.querySelector('#validation-display');
  const precision = panel.querySelector('#validation-precision');
  const precisionNote = panel.querySelector('#validation-precision-note');
  const screen = panel.querySelector('#validation-screen');
  const say = (text) => { status.textContent = text; };

  let items;
  try {
    items = await loadCatalog();
  } catch (error) {
    say(`The list of content could not be loaded: ${error.message}`);
    return;
  }
  if (select.options.length <= 1) {
    // By title within each category (the categories keep the catalog's order); a leading
    // bracket or quote does not count, so "(re)Wired" goes with the Rs.
    const key = (item) => item.title.replace(/^[^\p{L}\p{N}]+/u, '');
    const byName = [...items.entries()].sort(([, a], [, b]) =>
      key(a).localeCompare(key(b), 'en', { sensitivity: 'base', numeric: true }));
    const groups = new Map();
    for (const item of items) {
      if (groups.has(item.category)) continue;
      const group = document.createElement('optgroup');
      group.label = item.category;
      groups.set(item.category, group);
      select.append(group);
    }
    for (const [index, item] of byName) {
      groups.get(item.category).append(new Option(item.title, String(index)));
    }
  }

  const picked = () => items[Number(select.value)] ?? null;

  /**
   * Says so when the machine is not stepped as the menu reads: what is plugged in it needs every
   * tick, `auto` has no short cuts on a CPC+, or it gave up the picture's detail to keep up.
   */
  function showPrecision() {
    const shown = currentEmulator()?.precision ?? '';
    const kept = /^ga \((.+)\)$/.exec(shown);
    const what = { card: 'expansion card', RAM: '4 MB RAM card', printer: 'printer', device: 'joystick port device' };
    let note = '';
    if (precision.value !== 'ga' && kept) {
      note = `This machine stays at 16 MHz: its ${what[kept[1]] ?? kept[1]} is stepped on every tick.`;
    } else if (shown === 'auto, too slow') {
      note = 'This computer does not keep up with every detail of the picture: the machine is stepped at 4 MHz for now.';
    } else if (shown === 'auto' && /plus|gx4000/.test(picked()?.config?.model ?? '')) {
      note = 'On a CPC+, auto steps every tick (16 MHz): 4 MHz is faster.';
    }
    precisionNote.hidden = !note;
    if (precisionNote.textContent !== note) precisionNote.textContent = note;
  }

  function describe(item) {
    info.replaceChildren();
    crtcLabel.hidden = !item?.crtcs;
    if (!item) return;
    if (item.crtcs) {
      const keep = crtcSelect.value;
      crtcSelect.replaceChildren(...item.crtcs.map((crtc) => new Option(`CRTC ${crtc}`, String(crtc))));
      crtcSelect.value = item.crtcs.map(String).includes(keep) ? keep : String(item.config?.crtc ?? item.crtcs[0]);
    }
    const machine = [
      { '464': 'CPC 464', '664': 'CPC 664', '6128': 'CPC 6128', '464plus': '464+', '6128plus': '6128+', gx4000: 'GX4000' }[item.config?.model ?? '6128'],
      // a CPC+'s CRTC is its ASIC
      item.crtcs || /plus|gx4000/.test(item.config?.model ?? '') ? null : `CRTC ${item.config?.crtc ?? 0}`,
      item.config?.ramKb ? `${item.config.ramKb}K` : null,
      item.config?.driveA ? `${item.config.driveA}" drive A` : null,
      item.config?.playcity ? 'PlayCity' : null,
      item.config?.mouse ? { gunstick: 'Gunstick light gun', kempston: 'Kempston mouse', amx: 'AMX mouse' }[item.config.mouse] : null,
    ].filter(Boolean).join(', ');
    const description = document.createElement('p');
    description.textContent = item.description;
    const meta = document.createElement('p');
    meta.className = 'meta';
    meta.textContent = machine;
    info.append(description, meta);
    if (item.notes) {
      const notes = document.createElement('p');
      notes.className = 'meta';
      notes.textContent = item.notes;
      info.append(notes);
    }
  }

  async function run() {
    const item = picked();
    describe(item);
    if (!item) return;
    const crtc = item.crtcs ? Number(crtcSelect.value) : item.config?.crtc;
    const config = { ...item.config, precision: precision.value, display: display.value, menu: false };
    if (crtc !== undefined) config.crtc = crtc;
    say(`loading ${item.title}…`);
    try {
      const emu = await mountEmulator(screen, config);
      emu.on('error', (error) => say(`error: ${error.message ?? error}`));
      emu.on('csl-done', (report) => {
        if (currentEmulator() !== emu) return;
        say(report.error ? `script error: ${report.error}` : `${item.title}: the script is over, the machine runs on`);
      });
      const script = await scriptOf(item, crtc);
      const files = {};
      for (const path of item.files) files[nameFor(path, script.dir)] = url(path);
      if (item.start.kind === 'cartridge') {
        // a cartridge boots by itself: no script
        await emu.insertCartridge(url(item.start.cartridge), item.start.entry);
        emu.start();
      } else {
        await emu.runCsl(script.text, { files });
      }
      if (currentEmulator() === emu) {
        showPrecision();
        say(`${item.title}: running`);
        emu.canvas.focus({ preventScroll: true });
      }
    } catch (error) {
      if (error?.name !== 'AbortError') say(error.message ?? String(error));
    }
  }

  select.onchange = () => { unlockAudio(); run(); };
  crtcSelect.onchange = () => { unlockAudio(); run(); };
  panel.querySelector('#validation-restart').onclick = () => { unlockAudio(); run(); };
  panel.querySelector('#validation-fullscreen').onclick = () => currentEmulator()?.fullscreen();
  display.onchange = () => currentEmulator()?.setDisplay(display.value);
  // 16 MHz, 4 MHz or auto: the machine runs on, stepped the other way from its next instruction
  precision.onchange = async () => {
    await currentEmulator()?.setPrecision(precision.value);
    showPrecision();
  };

  // ?run=<id> (or the item kept selected from an earlier visit of the tab) starts at once
  const wanted = new URLSearchParams(location.search).get('run');
  const index = items.findIndex((item) => item.id === wanted);
  if (index >= 0 && select.value === '') select.value = String(index);
  if (picked()) await run();
  else describe(null);
  showPrecision();
  // (auto falls back, and comes back, as the machine runs)
  clearInterval(noteTimer);
  noteTimer = setInterval(showPrecision, 1000);
}

export function leave() { clearInterval(noteTimer); }
