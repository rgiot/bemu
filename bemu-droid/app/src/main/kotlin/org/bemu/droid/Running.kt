package org.bemu.droid

import org.json.JSONObject

/**
 * The machine that runs: the [model] of the settings, or the one a cartridge needs. [console]: it is
 * played as a GX4000 (a cartridge, no keyboard needed but for the pause button, which is P).
 */
data class Running(val model: String, val console: Boolean = false) {
    /** Its joystick is the pad sold with the CPC+ and the GX4000. */
    val gxPad: Boolean get() = model == "gx4000" || model.endsWith("plus")

    companion object {
        /** What [Native.machine] answers; the [model] of the settings when it cannot be read. */
        fun parse(json: String, model: String): Running = try {
            JSONObject(json).let { Running(it.getString("model"), it.optBoolean("console")) }
        } catch (e: Exception) {
            Running(model, model == "gx4000")
        }
    }
}
