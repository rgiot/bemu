package org.bemu.droid

import kotlin.math.abs
import kotlin.math.hypot

/** A key: its label, the firmware's key number (matrix line * 8 + bit), its width in key units. */
data class CpcKey(val label: String, val number: Int, val width: Float = 1f)

/** The firmware's numbers of the keys the keyboard treats apart. */
object Keys {
    const val SHIFT = 21
    const val CONTROL = 23
    const val SPACE = 47
    const val RETURN = 18
    const val ESCAPE = 66
    const val ONE = 64
    /** Also the pause button of a GX4000, wired to it. */
    const val P = 27
}

/**
 * Where a key is on its board, in key units. [step]: its lower half starts that much further right
 * (RETURN). ([sideX], [sideY]): a cursor key of the 664, a side of the square around COPY, which way
 * it is from there.
 */
data class PlacedKey(
    val key: CpcKey,
    val x: Float,
    val y: Float,
    val height: Float = 1f,
    val step: Float = 0f,
    val sideX: Int = 0,
    val sideY: Int = 0,
) {
    val isSide get() = sideX != 0 || sideY != 0

    /** The middle of the square it is a side of. */
    val hubX get() = x + key.width / 2 - sideX
    val hubY get() = y + height / 2 - sideY

    val right get() = x + key.width
    val bottom get() = y + height

    /** How far ([px], [py]) is from it, in key units: 0 on it. */
    fun distance(px: Float, py: Float): Float {
        val left = if (py > y + height / 2) x + step else x
        val beside = hypot(maxOf(left - px, px - right, 0f), maxOf(y - py, py - bottom, 0f))
        if (!isSide) return beside
        // (the corners of the square: the side they are nearer to)
        val along = (px - hubX) * sideX + (py - hubY) * sideY
        val across = abs((px - hubX) * sideY + (py - hubY) * sideX)
        return beside + maxOf(across - along, 0f)
    }
}

/** Keys laid out as on a machine, [width] by [height] key units. */
class KeyBoard(val keys: List<PlacedKey>, val width: Float, val height: Float) {
    /** The key under a finger at ([x], [y]), or the one it nearly touches; null far from them all. */
    fun at(x: Float, y: Float): PlacedKey? =
        keys.minByOrNull { it.distance(x, y) }?.takeIf { it.distance(x, y) < 0.3f }
}

/** A row of keys one after the other, from [x]. */
private fun row(y: Float, x: Float, vararg keys: CpcKey): List<PlacedKey> {
    var at = x
    return keys.map { key -> PlacedKey(key, at, y).also { at += key.width } }
}

private val DIGITS = arrayOf(
    CpcKey("ESC", 66), CpcKey("1", 64), CpcKey("2", 65), CpcKey("3", 57), CpcKey("4", 56),
    CpcKey("5", 49), CpcKey("6", 48), CpcKey("7", 41), CpcKey("8", 40), CpcKey("9", 33),
    CpcKey("0", 32), CpcKey("-", 25), CpcKey("^", 24), CpcKey("CLR", 16),
)
private val TOP = arrayOf(
    CpcKey("TAB", 68, 1.5f), CpcKey("Q", 67), CpcKey("W", 59), CpcKey("E", 58), CpcKey("R", 50),
    CpcKey("T", 51), CpcKey("Y", 43), CpcKey("U", 42), CpcKey("I", 35), CpcKey("O", 34),
    CpcKey("P", 27), CpcKey("@", 26), CpcKey("[", 17),
)
private val HOME = arrayOf(
    CpcKey("CAPS\nLOCK", 70, 1.75f), CpcKey("A", 69), CpcKey("S", 60), CpcKey("D", 61), CpcKey("F", 53),
    CpcKey("G", 52), CpcKey("H", 44), CpcKey("J", 45), CpcKey("K", 37), CpcKey("L", 36),
    CpcKey(":", 29), CpcKey(";", 28), CpcKey("]", 19),
)
private val BOTTOM = arrayOf(
    CpcKey("SHIFT", Keys.SHIFT, 2.25f), CpcKey("Z", 71), CpcKey("X", 63), CpcKey("C", 62),
    CpcKey("V", 55), CpcKey("B", 54), CpcKey("N", 46), CpcKey("M", 38), CpcKey(",", 39),
    CpcKey(".", 31), CpcKey("/", 30), CpcKey("\\", 22),
)

/** The rows every machine has, its DEL, its right SHIFT and its big key ([enter]) as wide as they are. */
private fun letters(enter: String, del: Float, shift: Float) =
    row(0f, 0f, *DIGITS, CpcKey("DEL", 79, del)) + row(1f, 0f, *TOP) + row(2f, 0f, *HOME) +
        row(3f, 0f, *BOTTOM, CpcKey("SHIFT", Keys.SHIFT, shift)) +
        PlacedKey(CpcKey(enter, Keys.RETURN, del + 0.5f), 13.5f, 1f, height = 2f, step = 0.25f)

/** The function keys from f7 to f3, three rows of the numeric pad, at ([x], [y]). */
private fun functions(x: Float, y: Float) =
    row(y, x, CpcKey("f7", 10), CpcKey("f8", 11), CpcKey("f9", 3)) +
        row(y + 1, x, CpcKey("f4", 20), CpcKey("f5", 12), CpcKey("f6", 4)) +
        row(y + 2, x, CpcKey("f1", 13), CpcKey("f2", 14), CpcKey("f3", 5))

/**
 * A machine's keyboard: [main] is the letters' block and [side] the rest, one under the other on a
 * narrow screen; [wide] is both side by side.
 */
class CpcBoards(val main: KeyBoard, val side: KeyBoard, val wide: KeyBoard)

/** The 6128 and the CPC+: RETURN and ENTER, the cursor keys at the foot of the function keys. */
private val BOARDS_6128: CpcBoards = run {
    val main = letters("RETURN", 1f, 1.75f) +
        row(4f, 0f, CpcKey("CONTROL", Keys.CONTROL, 2.25f), CpcKey("COPY", 9, 1.75f), CpcKey("", Keys.SPACE, 8f), CpcKey("ENTER", 6, 3f))
    fun side(x: Float) = functions(x, 0f) +
        row(3f, x, CpcKey("f0", 15), CpcKey("↑", 0), CpcKey("f.", 7)) +
        row(4f, x, CpcKey("←", 8), CpcKey("↓", 2), CpcKey("→", 1))
    CpcBoards(KeyBoard(main, 15f, 5f), KeyBoard(side(0f), 3f, 5f), KeyBoard(main + side(15.15f), 18.15f, 5f))
}

/**
 * The 464 and the 664: a big ENTER, CTRL after the space bar, the cursor keys in a cross around
 * COPY ([square]: the four sides of a square, as on the 664). They are above the numeric pad on the
 * machine, where a phone has its picture: beside it.
 */
private fun oldBoards(square: Boolean): CpcBoards {
    val main = letters("ENTER", 1.25f, 2f) + row(4f, 3.25f, CpcKey("", Keys.SPACE, 9f), CpcKey("CTRL", Keys.CONTROL))
    fun pad(x: Float, y: Float) = functions(x, y) + row(y + 3, x, CpcKey("f0", 15), CpcKey("f.", 7), CpcKey("ENTER", 6))
    fun cross(x: Float, y: Float) = if (square) {
        listOf(
            PlacedKey(CpcKey("↑", 0, 3f), x, y, sideY = -1),
            PlacedKey(CpcKey("←", 8), x, y, height = 3f, sideX = -1),
            PlacedKey(CpcKey("COPY", 9), x + 1, y + 1),
            PlacedKey(CpcKey("→", 1), x + 2, y, height = 3f, sideX = 1),
            PlacedKey(CpcKey("↓", 2, 3f), x, y + 2, sideY = 1),
        )
    } else {
        row(y, x + 1, CpcKey("↑", 0)) + row(y + 1, x, CpcKey("←", 8), CpcKey("COPY", 9), CpcKey("→", 1)) +
            row(y + 2, x + 1, CpcKey("↓", 2))
    }
    return CpcBoards(
        KeyBoard(main, 15.25f, 5f),
        KeyBoard(cross(0f, 0.5f) + pad(3.5f, 0f), 6.5f, 4f),
        KeyBoard(main + pad(15.55f, 1f) + cross(18.8f, 1f), 21.8f, 5f),
    )
}

private val BOARDS_464 = oldBoards(square = false)
private val BOARDS_664 = oldBoards(square = true)

/** The keyboard of [model] (a GX4000, which has none, gets its sisters'). */
fun boardsOf(model: String): CpcBoards = when (model) {
    "464" -> BOARDS_464
    "664" -> BOARDS_664
    else -> BOARDS_6128
}

/** Every key once: what a button over the game can be. */
val ALL_KEYS: List<CpcKey> = BOARDS_6128.wide.keys.map { if (it.key.number == Keys.SPACE) CpcKey("SPACE", Keys.SPACE) else it.key }
    .distinctBy { it.number }

/**
 * The fingers on a board: each holds the key it came down on. SHIFT and CONTROL touched alone stay
 * down for the next key (a phone is held by the hand that would hold them); [onKey] is told.
 */
class HeldKeys(private val onKey: (number: Int, down: Boolean) -> Unit) {
    private val fingers = mutableMapOf<Long, Int>()
    private val latched = mutableSetOf<Int>()
    /** The modifiers that served while held: not for the next key. */
    private val served = mutableSetOf<Int>()

    /** The keys down now. */
    val down: Set<Int> get() = fingers.values.toSet() + latched

    private fun modifier(number: Int) = number == Keys.SHIFT || number == Keys.CONTROL

    fun press(finger: Long, number: Int) {
        fingers[finger] = number
        if (modifier(number)) {
            // (touched again, a latched one is let go: as it comes up)
            if (latched.remove(number)) served += number else served -= number
        } else {
            served += fingers.values.filter(::modifier)
        }
        onKey(number, true)
    }

    fun release(finger: Long) {
        val number = fingers.remove(finger) ?: return
        if (number in fingers.values) return
        if (modifier(number)) {
            if (number in served) onKey(number, false) else latched += number
            served -= number
        } else {
            onKey(number, false)
            if (fingers.values.all(::modifier)) {
                latched.forEach { onKey(it, false) }
                latched.clear()
            }
        }
    }

    /** All let go (the keyboard goes). */
    fun releaseAll() {
        down.forEach { onKey(it, false) }
        fingers.clear()
        latched.clear()
        served.clear()
    }
}
