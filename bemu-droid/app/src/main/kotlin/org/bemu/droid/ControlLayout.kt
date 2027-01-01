package org.bemu.droid

import org.json.JSONArray
import org.json.JSONObject

/** Where a control is: its middle, as a share of the screen's width and height, and its size (1: normal). */
data class Spot(val x: Float, val y: Float, val scale: Float = 1f) {
    fun moved(dx: Float, dy: Float) = copy(x = (x + dx).coerceIn(0f, 1f), y = (y + dy).coerceIn(0f, 1f))

    fun resized(by: Float) = copy(scale = (scale * by).coerceIn(MIN_SCALE, MAX_SCALE))

    fun toJson(): JSONObject = JSONObject().put("x", x.toDouble()).put("y", y.toDouble()).put("scale", scale.toDouble())

    companion object {
        const val MIN_SCALE = 0.5f
        const val MAX_SCALE = 2f

        /** The spot saved, or [default]; always on the screen and of a size that can be touched. */
        fun fromJson(o: JSONObject?, default: Spot): Spot {
            fun read(name: String, or: Float): Float =
                o?.optDouble(name, or.toDouble())?.toFloat()?.takeIf { it.isFinite() } ?: or
            return Spot(
                read("x", default.x).coerceIn(0f, 1f),
                read("y", default.y).coerceIn(0f, 1f),
                read("scale", default.scale).coerceIn(MIN_SCALE, MAX_SCALE),
            )
        }
    }
}

/** A button over the game that holds a key of the CPC (the firmware's [number]). */
data class KeyButton(val label: String, val number: Int, val spot: Spot)

/** The touch controls over the game, in one orientation of the phone. */
data class ControlLayout(val stick: Spot, val fire: Spot, val fire2: Spot, val keys: List<KeyButton>) {
    /** The control [id]: [STICK], [FIRE], [FIRE_2], or from [KEY] on the keys. */
    fun spot(id: Int): Spot? = when (id) {
        STICK -> stick
        FIRE -> fire
        FIRE_2 -> fire2
        else -> keys.getOrNull(id - KEY)?.spot
    }

    fun with(id: Int, spot: Spot): ControlLayout = when (id) {
        STICK -> copy(stick = spot)
        FIRE -> copy(fire = spot)
        FIRE_2 -> copy(fire2 = spot)
        else -> copy(keys = keys.mapIndexed { index, key -> if (index == id - KEY) key.copy(spot = spot) else key })
    }

    /** With a key more, in the middle of the screen (to be moved); as it is when it is there already. */
    fun plusKey(label: String, number: Int): ControlLayout =
        if (keys.any { it.number == number }) this else copy(keys = keys + KeyButton(label, number, Spot(0.5f, 0.5f)))

    /** Without the key [id] (the stick and the fire buttons stay). */
    fun without(id: Int): ControlLayout = copy(keys = keys.filterIndexed { index, _ -> index != id - KEY })

    fun toJson(): JSONObject = JSONObject()
        .put("stick", stick.toJson())
        .put("fire", fire.toJson())
        .put("fire2", fire2.toJson())
        .put("keys", JSONArray(keys.map { it.spot.toJson().put("label", it.label).put("number", it.number) }))

    companion object {
        const val STICK = 0
        const val FIRE = 1
        const val FIRE_2 = 2
        const val KEY = 3

        /** The stick under the left thumb, the fire buttons under the right one, beside the picture. */
        val LANDSCAPE = ControlLayout(
            stick = Spot(0.10f, 0.70f),
            fire = Spot(0.87f, 0.80f),
            fire2 = Spot(0.95f, 0.56f),
            keys = listOf(KeyButton("SPACE", Keys.SPACE, Spot(0.94f, 0.32f))),
        )

        /** The same under the picture. */
        val PORTRAIT = ControlLayout(
            stick = Spot(0.25f, 0.72f),
            fire = Spot(0.66f, 0.78f),
            fire2 = Spot(0.87f, 0.69f),
            keys = listOf(KeyButton("SPACE", Keys.SPACE, Spot(0.80f, 0.56f))),
        )

        /** The layout saved, what is missing of it from [default]. */
        fun fromJson(o: JSONObject?, default: ControlLayout): ControlLayout {
            if (o == null) return default
            val keys = o.optJSONArray("keys")
            return ControlLayout(
                Spot.fromJson(o.optJSONObject("stick"), default.stick),
                Spot.fromJson(o.optJSONObject("fire"), default.fire),
                Spot.fromJson(o.optJSONObject("fire2"), default.fire2),
                if (keys == null) {
                    default.keys
                } else {
                    (0 until keys.length()).mapNotNull { keys.optJSONObject(it) }
                        .filter { it.optInt("number", -1) in 0..79 }
                        .map { KeyButton(it.optString("label"), it.getInt("number"), Spot.fromJson(it, Spot(0.5f, 0.5f))) }
                },
            )
        }
    }
}
