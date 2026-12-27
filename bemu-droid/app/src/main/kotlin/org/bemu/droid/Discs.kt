package org.bemu.droid

import org.json.JSONObject

/** One of the discs at hand for drive A (see [Native.discs]). */
data class DiscAtHand(val name: String, val inDrive: Boolean)

/**
 * The discs at hand for drive A: the disc started and the other discs of its archive, then those
 * inserted since. [side] is the side up ("A" or "B") of the disc in the drive when it can be turned
 * over for its other side, else null.
 */
data class DiscsAtHand(val discs: List<DiscAtHand> = emptyList(), val side: String? = null) {
    companion object {
        /** What [Native.discs] answers; nothing at hand when it cannot be read. */
        fun parse(json: String): DiscsAtHand =
            try {
                val o = JSONObject(json)
                val array = o.optJSONArray("discs")
                val discs = (0 until (array?.length() ?: 0)).map { index ->
                    val disc = array!!.getJSONObject(index)
                    DiscAtHand(disc.optString("name"), disc.optBoolean("in_drive"))
                }
                DiscsAtHand(discs, if (o.isNull("side")) null else o.optString("side").ifEmpty { null })
            } catch (e: Exception) {
                DiscsAtHand()
            }
    }
}
