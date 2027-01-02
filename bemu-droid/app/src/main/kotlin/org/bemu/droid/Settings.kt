package org.bemu.droid

import android.content.Context
import android.content.res.Resources
import org.json.JSONObject
import java.util.Locale

/**
 * The app's settings. The emulator reads [toEngineJson] (rust/src/config.rs); the app keeps
 * [toPrefsJson], which also has what only the app uses. The defaults: a 6128 on its CTM644 colour
 * monitor, no extension, autorun, and the language of the phone: the
 * French, Spanish or Danish ROMs and their keyboard on a phone in that language, the English ones otherwise. The CTM is the
 * most demanding: turn it off (raw picture) on a phone too slow for it.
 */
data class Settings(
    val model: String = "6128",
    /** "auto" (the phone's language), "en", "fr", "es" or "dk". */
    val languageChoice: String = AUTO,
    /** The CRTC: "auto" (the model's), "0", "1" (a 1A), "1B", "2", "3" or "4". */
    val crtc: String = AUTO,
    /** "ctm" (the colour monitor; a CPC+ has its own), "gt65" (green), "mm12" (grey) or "raw" (no monitor). */
    val monitor: String = "ctm",
    /** The cabinet of the monitor is drawn around the picture, in landscape (see [Bezel]). */
    val bezel: Boolean = false,
    val m4: Boolean = false,
    val m4Wifi: Boolean = false,
    val rulezcharge: Boolean = false,
    val unidos: Boolean = false,
    val playcity: Boolean = false,
    /**
     * What a finger on the picture moves: "none", "kempston" (a Kempston mouse), "amx" (an AMX
     * mouse) or "gunstick" (MHT's light gun).
     */
    val mouse: String = "none",
    val autorun: Boolean = true,
    val audio: Boolean = true,
    /** A short vibration when a key, the stick or a fire button is touched. */
    val vibrate: Boolean = true,
    /** The screen's orientation: "landscape", "portrait" or "auto" (follows the device). */
    val orientation: String = "auto",
    /** The home screen offers the latest demos and games: it asks the network. */
    val offer: Boolean = true,
    /** The stick and the fire buttons over the game (hidden while a gamepad is used). */
    val joystick: Boolean = true,
    /** The speed of the emulation written over the picture. */
    val speed: Boolean = false,
    /** Where the touch controls are, the phone held either way. */
    val landscape: ControlLayout = ControlLayout.LANDSCAPE,
    val portrait: ControlLayout = ControlLayout.PORTRAIT,
) {
    /** Hardware and ROM changes require rebuilding the CPC. */
    fun requiresRestart(other: Settings, locale: Locale = phoneLocale()): Boolean =
        model != other.model || crtc != other.crtc || language(locale) != other.language(locale) ||
            m4 != other.m4 || m4Wifi != other.m4Wifi || rulezcharge != other.rulezcharge ||
            unidos != other.unidos || playcity != other.playcity

    /** The CPC's language: the one chosen, or the phone's ([locale]) with "auto". */
    fun language(locale: Locale = phoneLocale()): String =
        if (languageChoice == AUTO) languageFor(locale) else languageChoice

    /** These settings on the machine of [other]: what [requiresRestart] compares. */
    fun withMachineOf(other: Settings) = copy(
        model = other.model, crtc = other.crtc, languageChoice = other.languageChoice, m4 = other.m4, m4Wifi = other.m4Wifi,
        rulezcharge = other.rulezcharge, unidos = other.unidos, playcity = other.playcity,
    )

    /** These settings for a program made for [model] (null: any); a CPC+ chosen is as good as another. */
    fun on(model: String?) = if (model == null || (model.endsWith("plus") && this.model.endsWith("plus"))) this else copy(model = model)

    /** These settings on the machine of a program saved ([json]: the emulator's settings, as [toEngineJson]). */
    fun withMachineOf(json: String, locale: Locale = phoneLocale()): Settings = try {
        val o = JSONObject(json)
        val language = o.optString("language", language(locale))
        copy(
            model = o.optString("model", model),
            crtc = if (o.isNull("crtc")) AUTO else CRTCS.find { it.equals(o.get("crtc").toString().removeSuffix("A"), true) } ?: AUTO,
            languageChoice = if (language == language(locale)) languageChoice else language,
            m4 = o.optBoolean("m4"),
            m4Wifi = o.optBoolean("m4Wifi"),
            rulezcharge = o.optBoolean("rulezcharge"),
            unidos = o.optBoolean("unidos"),
            playcity = o.optBoolean("playcity"),
        )
    } catch (e: Exception) {
        this
    }

    /** What the emulator is configured with. */
    fun toEngineJson(locale: Locale = phoneLocale()): String = JSONObject()
        .put("model", model)
        .put("language", language(locale))
        .put("display", monitor)
        .put("m4", m4)
        .put("m4Wifi", m4Wifi)
        .put("rulezcharge", rulezcharge)
        .put("unidos", unidos)
        .put("playcity", playcity)
        .put("mouse", mouse)
        .put("autorun", autorun)
        .put("audio", audio)
        .apply { if (crtc != AUTO) put("crtc", crtc) }
        .toString()

    /** What the app saves. */
    fun toPrefsJson(): String = JSONObject()
        .put("model", model)
        .put("languageChoice", languageChoice)
        .put("crtc", crtc)
        .put("monitor", monitor)
        .put("bezel", bezel)
        .put("m4", m4)
        .put("m4Wifi", m4Wifi)
        .put("rulezcharge", rulezcharge)
        .put("unidos", unidos)
        .put("playcity", playcity)
        .put("mouse", mouse)
        .put("autorun", autorun)
        .put("audio", audio)
        .put("vibrate", vibrate)
        .put("orientation", orientation)
        .put("joystick", joystick)
        .put("offer", offer)
        .put("speed", speed)
        .put("landscape", landscape.toJson())
        .put("portrait", portrait.toJson())
        .toString()

    fun save(context: Context) {
        context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).edit()
            .putString(KEY, toPrefsJson())
            .apply()
    }

    companion object {
        private const val PREFERENCES = "bemu"
        private const val KEY = "settings"
        const val AUTO = "auto"

        val MODELS = listOf("464", "664", "6128", "6128plus", "464plus", "gx4000")
        val CRTCS = listOf(AUTO, "0", "1", "1B", "2", "3", "4")
        val MONITORS = listOf("ctm", "gt65", "mm12", "raw")

        /** The CPC's language for a phone in [locale]: French for any French locale, English otherwise. */
        fun languageFor(locale: Locale): String = when (locale.language) {
            "fr", "es" -> locale.language
            "da" -> "dk"
            else -> "en"
        }

        /** The phone's language (the system's, not only this app's). */
        fun phoneLocale(): Locale = Resources.getSystem().configuration.locales[0] ?: Locale.getDefault()

        fun load(context: Context): Settings {
            val json = context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).getString(KEY, null)
            return json?.let(::fromPrefsJson) ?: Settings()
        }

        /** The saved settings; null when they cannot be read. */
        fun fromPrefsJson(json: String): Settings? = try {
            val o = JSONObject(json)
            val d = Settings()
            Settings(
                model = o.optString("model", d.model),
                // the first version saved "language" (English unless chosen): the phone's from now on
                languageChoice = o.optString("languageChoice", AUTO),
                crtc = o.optString("crtc", d.crtc).takeIf { it in CRTCS } ?: d.crtc,
                // the versions before kept "ctm" (or "display"): the CTM or the raw picture
                monitor = when {
                    o.has("monitor") -> o.optString("monitor").takeIf { it in MONITORS } ?: d.monitor
                    o.has("ctm") -> if (o.optBoolean("ctm")) "ctm" else "raw"
                    else -> if (o.optString("display") == "raw") "raw" else d.monitor
                },
                bezel = o.optBoolean("bezel", d.bezel),
                // extensions are off by default: the user opts in, and what was chosen is kept
                m4 = o.optBoolean("m4", d.m4),
                m4Wifi = o.optBoolean("m4Wifi", d.m4Wifi),
                rulezcharge = o.optBoolean("rulezcharge", d.rulezcharge),
                unidos = o.optBoolean("unidos", d.unidos),
                playcity = o.optBoolean("playcity", d.playcity),
                mouse = o.optString("mouse", d.mouse),
                autorun = o.optBoolean("autorun", d.autorun),
                audio = o.optBoolean("audio", d.audio),
                vibrate = o.optBoolean("vibrate", d.vibrate),
                orientation = o.optString("orientation", d.orientation),
                joystick = o.optBoolean("joystick", d.joystick),
                offer = o.optBoolean("offer", d.offer),
                speed = o.optBoolean("speed", d.speed),
                landscape = ControlLayout.fromJson(o.optJSONObject("landscape"), d.landscape),
                portrait = ControlLayout.fromJson(o.optJSONObject("portrait"), d.portrait),
            )
        } catch (e: Exception) {
            null
        }
    }
}
