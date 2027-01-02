package org.bemu.droid

import android.content.Context
import android.view.Surface
import java.nio.ByteBuffer

/**
 * The emulator, in Rust (libbemu_droid.so, see rust/src/jni_api.rs). Everything runs there: the
 * machine, the CRT drawn in the surface, the sound, the media and their autorun. A handle is one
 * emulator, its own thread.
 */
object Native {
    init {
        System.loadLibrary("bemu_droid")
    }

    /**
     * An emulator configured by [settings] (JSON, see [Settings]), its M4 SD card in [sdFolder]; 0 on
     * failure. The machine saved in [stateFolder] ([save]) comes back if it had these settings.
     */
    external fun create(context: Context, settings: String, sdFolder: String, stateFolder: String): Long

    /** The machine saved (settings, medium, snapshot), to come back if Android ends the app: null, or why not. */
    external fun save(handle: Long): String?

    /**
     * The machine saved in [folder], with its picture ([Program.picture]): null, or why not. Unlike
     * [save], it comes back whatever the settings then are.
     */
    external fun saveTo(handle: Long, folder: String): String?

    /**
     * The machine saved in [folder] back or, with [restart], its medium started again on a CPC of
     * the settings, its discs as they were written: "ok:" and the settings of the machine (JSON),
     * or "error:" and why (the machine is then as it was).
     */
    external fun loadFrom(handle: Long, folder: String, restart: Boolean): String

    /** A CPC as [settings] (JSON) say, with nothing in it: null, or why not. */
    external fun afresh(handle: Long, settings: String): String?

    external fun destroy(handle: Long)

    /** Drawn in [surface]; null when it is destroyed (returns once nothing draws in it). */
    external fun setSurface(handle: Long, surface: Surface?)

    external fun resize(handle: Long, width: Int, height: Int)

    external fun pause(handle: Long, paused: Boolean)

    /**
     * A disc, tape, cartridge or snapshot: "ok:" and what autorun types, or "error:" and why. Or
     * "groups:", nothing loaded, and the groups of a CRO, a line each: what tells it, a tab and
     * what it is; `name#told` loads one.
     */
    external fun load(handle: Long, name: String, bytes: ByteArray): String

    /**
     * A disc (or an archive of discs) put in drive A while the CPC runs on, nothing typed: the next
     * disc of a game. "ok:" and the name of the disc now in the drive, or "error:" and why.
     */
    external fun insert(handle: Long, name: String, bytes: ByteArray): String

    /**
     * The machine that runs, which a cartridge may have chosen: {"model": "6128plus", "console": a
     * cartridge is played, as on a GX4000}. See [Running].
     */
    external fun machine(handle: Long): String

    /**
     * The discs at hand for drive A (the disc started, the other discs of its archive, those
     * inserted since): {"discs": [{"name", "in_drive"}], "side": null | "A" | "B"} (the side up of
     * a disc that can be turned over). See [DiscsAtHand].
     */
    external fun discs(handle: Long): String

    /** The disc [index] of [discs] put in drive A, the CPC running on: as [insert]. */
    external fun changeDisc(handle: Long, index: Int): String

    /** The disc of drive A turned over: "ok:" and the side now up ("A" or "B"), or "error:" and why. */
    external fun turnDisc(handle: Long): String

    external fun reset(handle: Long)

    /** As fast as the phone can (at most 8 times a CPC) and silent, or back to a CPC's speed. */
    external fun fast(handle: Long, on: Boolean)

    /** What of the waits is skipped, run fast: 0 none, 1 the boot and the tapes, 2 the discs too. */
    external fun hurry(handle: Long, waits: Int)

    /** How many seconds the CPC can go back, two minutes at most; 0: not yet. */
    external fun past(handle: Long): Float

    /** The CPC as it was [seconds] before it was paused (0: then), its picture shown, to run on from there; false: it cannot be. */
    external fun goBack(handle: Long, seconds: Float): Boolean

    /** The picture shown, without the monitor, as a PNG (also while paused); null when there is none. */
    external fun picture(handle: Long): ByteArray?

    /** The machine filmed from now on, until [filmStop]: a film, for [Film] alone; 0 without an emulator. */
    external fun filmStart(handle: Long): Long

    external fun filmStop(handle: Long)

    /** The next shot of [film], waited for [millis]: when it is, in microseconds; -1: no more, -2: not yet. */
    external fun filmNext(film: Long, millis: Int): Long

    /** The sound of the shot: 16 bits, stereo, 48 kHz. */
    external fun filmSound(film: Long): ByteArray

    external fun filmHasPicture(film: Long): Boolean

    /** The picture of the shot in an encoder's planes (direct buffers) and their strides. */
    external fun filmPaint(
        film: Long, width: Int, height: Int, y: ByteBuffer, yLine: Int,
        u: ByteBuffer, uLine: Int, uPixel: Int, v: ByteBuffer, vLine: Int, vPixel: Int,
    )

    external fun filmFree(film: Long)

    /** New settings (JSON): null, or why they were refused. */
    external fun configure(handle: Long, settings: String): String?

    external fun defaultSettings(): String

    /** Typed on the CPC keyboard; CSL escapes: \(RET), \(ESC)... */
    external fun typeText(handle: Long, text: String)

    /** The CPC key of the firmware's [number] (matrix line * 8 + bit) held or released. */
    external fun key(handle: Long, number: Int, down: Boolean)

    external fun releaseKeys(handle: Long)

    /** The joystick of [player], 0 or 1, by its [Joystick] bits: up 1, down 2, left 4, right 8, fire 1 16, fire 2 32. */
    external fun joystick(handle: Long, player: Int, bits: Int)

    /**
     * A finger on the surface at ([x], [y]) surface pixels, moved by ([dx], [dy]); [click]: a tap
     * there (the mouse's left button, the gun's trigger). The CPC's mouse, if one is plugged.
     */
    external fun pointer(handle: Long, x: Float, y: Float, dx: Float, dy: Float, click: Boolean)

    /**
     * The keycaps in [language] ("en", "fr"): 80 lines by the firmware's key numbers, "normal<TAB>shifted",
     * empty for a key that types no printable character.
     */
    external fun keyLegends(language: String): String

    /** Whether the phone was found too slow for the CRT since the last call (the picture is raw now). */
    external fun takeCrtDropped(handle: Long): Boolean

    /** The CRT back, too slow as it is (the user asked). */
    external fun keepCrt(handle: Long)

    /** Whether the GPU draws the CRT (else the picture is raw). */
    external fun hasCrt(handle: Long): Boolean

    /** A periodically updated graphics and timing snapshot. */
    external fun diagnostics(handle: Long): String

    // The online catalogues: "demozoo", "pouet", "power" (CPC Power), "rulez" (CPCRulez). Every call
    // below blocks (the network): call them off the main thread. Results are JSON, or
    // {"error": "..."} (an error starting with "needs-key:" asks for the Demozoo API key).

    /**
     * The search form of a catalogue: {"name", "fields": [{"key", "label", "kind": "text"|"choice",
     * "choices": [{"value", "label"}]}], "secret": null | {"name", "what", "help_url", "set"}}.
     */
    external fun catalogueFields(catalogue: String): String

    /**
     * Page [page] (from 0) of what [query] ({"text": "...", "fields": {"key": "value"}}) finds:
     * {"entries": [{"id", "title", "authors", "kind", "date"}], "number", "more", "total"}.
     */
    external fun catalogueSearch(catalogue: String, query: String, page: Int): String

    /**
     * The sheet of the production [id]: {"title", "authors": [], "date", "kind", "platforms": [],
     * "description", "screenshot": null | url, "links": [{"label", "url"}]}.
     */
    external fun catalogueSheet(catalogue: String, id: String): String

    /**
     * What a link gives: {"type": "file", "name", "token"}, {"type": "captcha", "state", "token"}
     * (the token is the captcha's image) or {"type": "page", "url"}. The bytes of a token are
     * fetched once with [catalogueTake].
     */
    external fun catalogueResolve(catalogue: String, label: String, url: String): String

    /** The user's answer to a captcha ([state] from [catalogueResolve]); the same result (maybe another captcha). */
    external fun catalogueAnswer(catalogue: String, state: String, answer: String): String

    /** The file or the captcha image kept under [token] (once); null when it is gone. */
    external fun catalogueTake(token: Long): ByteArray?

    /** A picture (a screenshot); null when it cannot be fetched. */
    external fun catalogueImage(catalogue: String, url: String): ByteArray?

    /** Keeps a secret (the Demozoo API key is "demozoo"): null, or why it could not. */
    external fun catalogueSetSecret(name: String, value: String): String?
}
