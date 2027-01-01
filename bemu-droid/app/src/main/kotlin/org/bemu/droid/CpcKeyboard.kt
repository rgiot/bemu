package org.bemu.droid

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathOperation
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.pointer.changedToDownIgnoreConsumed
import androidx.compose.ui.input.pointer.changedToUpIgnoreConsumed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** The colours of a key: its top, and what is printed on it. */
data class Cap(val top: Color, val ink: Color)

/**
 * The colours of a machine's keyboard; [caps] has the keys that are not as the [letters]. [digits]:
 * its numeric pad has digits alone, not the names of the function keys.
 */
class KeyboardLook(val case: Color, val letters: Cap, val caps: Map<Int, Cap> = emptyMap(), val digits: Boolean = false) {
    fun of(number: Int) = caps[number] ?: letters
}

private infix fun Cap.on(numbers: List<Int>) = numbers.associateWith { this }

private val MODIFIERS = listOf(68, 70, Keys.SHIFT, Keys.CONTROL)
private val CURSORS = listOf(0, 1, 2, 8)
private val INK = Color(0xFF25252B)
private val PRINT = Color(0xFFEDEDE6)

/** The 464: dark keys, the others green, red and blue. */
private val LOOK_464 = KeyboardLook(
    Color(0xFF26252D),
    Cap(Color(0xFF34333A), PRINT),
    (Cap(Color(0xFF2F9E58), PRINT) on MODIFIERS + listOf(79, 9)) +
        (Cap(Color(0xFFC3271B), PRINT) on listOf(Keys.ESCAPE)) +
        (Cap(Color(0xFF2F47AE), PRINT) on listOf(Keys.RETURN, 6)),
    digits = true,
)

/** The 664: cream keys, the others sky blue. */
private val LOOK_664 = KeyboardLook(
    Color(0xFF38393B),
    Cap(Color(0xFFDCD9CF), INK),
    Cap(Color(0xFF9CCBEA), INK) on MODIFIERS + CURSORS + listOf(79, Keys.ESCAPE, Keys.RETURN, 6),
)

/** The 6128: every key the same light grey. */
private val LOOK_6128 = KeyboardLook(Color(0xFF201F25), Cap(Color(0xFFC4C3BB), INK))

/** The CPC+: a light case, the keys that type nothing a darker grey. */
private val LOOK_PLUS = KeyboardLook(
    Color(0xFFB9B9B7),
    Cap(Color(0xFFD9D7C8), INK),
    Cap(Color(0xFF96959B), INK) on MODIFIERS + CURSORS + listOf(16, 79, 9, 6, Keys.ESCAPE, Keys.RETURN),
)

/** The look of [model]'s keyboard. */
fun keyboardLook(model: String): KeyboardLook = when (model) {
    "464" -> LOOK_464
    "664" -> LOOK_664
    "6128" -> LOOK_6128
    else -> LOOK_PLUS
}

/** What is printed on a key whose legend is [text]: an arrow for ^, and the pad as the machine has it. */
private fun KeyboardLook.printed(text: String) = when {
    text == "f." || digits && text.length == 2 && text[0] == 'f' -> text.drop(1)
    else -> text.replace('^', '↑')
}

/**
 * The keyboard of the CPC, drawn as the machine has it: whole on a wide screen, its two blocks
 * under each other on a narrow one. Several keys can be held at once.
 */
@Composable
fun CpcKeyboard(model: String, onKey: (number: Int, down: Boolean) -> Unit, modifier: Modifier = Modifier) {
    val look = keyboardLook(model)
    val boards = boardsOf(model)
    BoxWithConstraints(
        modifier.background(look.case, RoundedCornerShape(10.dp)).padding(6.dp),
        contentAlignment = Alignment.Center,
    ) {
        if (maxWidth > maxHeight) {
            // (keys no taller than wide: as the machine's)
            val height = minOf(maxHeight, maxWidth * (boards.wide.height / boards.wide.width))
            Board(boards.wide, look, onKey, Modifier.fillMaxWidth().height(height))
        } else {
            val unit = minOf((maxHeight - 10.dp) / (boards.main.height + boards.side.height), 52.dp)
            val side = minOf(unit * 1.25f, maxWidth / boards.side.width)
            Column(verticalArrangement = Arrangement.spacedBy(10.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Board(boards.main, look, onKey, Modifier.fillMaxWidth().height(unit * boards.main.height))
                Board(boards.side, look, onKey, Modifier.width(side * boards.side.width).height(unit * boards.side.height))
            }
        }
    }
}

@Composable
private fun Board(board: KeyBoard, look: KeyboardLook, onKey: (Int, Boolean) -> Unit, modifier: Modifier) {
    val feedback by rememberUpdatedState(touchFeedback())
    val tell by rememberUpdatedState(onKey)
    val legends = LocalKeyLegends.current
    val measurer = rememberTextMeasurer(cacheSize = 128)
    var down by remember { mutableStateOf(emptySet<Int>()) }
    val held = remember { HeldKeys { number, pressed -> tell(number, pressed) } }
    DisposableEffect(Unit) { onDispose { held.releaseAll() } }
    Canvas(
        modifier.pointerInput(board) {
            awaitPointerEventScope {
                while (true) {
                    for (change in awaitPointerEvent().changes) {
                        if (change.changedToDownIgnoreConsumed()) {
                            val x = change.position.x / size.width * board.width
                            val y = change.position.y / size.height * board.height
                            board.at(x, y)?.let {
                                feedback()
                                held.press(change.id.value, it.key.number)
                            }
                        } else if (change.changedToUpIgnoreConsumed() || !change.pressed) {
                            held.release(change.id.value)
                        }
                        change.consume()
                    }
                    down = held.down
                }
            }
        },
    ) {
        val unit = Size(size.width / board.width, size.height / board.height)
        board.keys.forEach { key ->
            drawKey(key, unit, look.of(key.key.number), key.key.number in down, look.printed(keycapText(key.key, legends)), measurer)
        }
    }
}

/** A key: its skirt, its top lit from above, a little hollow, and what is printed on it. */
private fun DrawScope.drawKey(key: PlacedKey, unit: Size, cap: Cap, down: Boolean, text: String, measurer: TextMeasurer) {
    val small = minOf(unit.width, unit.height)
    val gap = small * 0.035f
    val sunk = if (down) small * 0.05f else 0f
    if (key.isSide) return drawSide(key, unit, cap, down, sunk)
    fun shape(side: Float, above: Float, below: Float, radius: Float, shift: Float): Path {
        val left = key.x * unit.width + gap + side
        val right = key.right * unit.width - gap - side
        val top = key.y * unit.height + gap + above + shift
        val bottom = key.bottom * unit.height - gap - below + shift
        val whole = Path().apply { addRoundRect(RoundRect(Rect(left, top, right, bottom), CornerRadius(radius))) }
        if (key.step == 0f) return whole
        // RETURN: the key beside its lower half takes a corner of it
        val corner = Path().apply {
            val middle = (key.y + key.height / 2) * unit.height - gap - below + shift
            addRoundRect(
                RoundRect(
                    Rect(left - 2 * radius, middle, left + key.step * unit.width, bottom + 2 * radius),
                    topRight = CornerRadius(radius * 0.6f),
                ),
            )
        }
        return Path().apply { op(whole, corner, PathOperation.Difference) }
    }
    val y0 = key.y * unit.height
    val y1 = key.bottom * unit.height
    val skirt = shape(0f, 0f, 0f, small * 0.1f, 0f)
    drawPath(
        skirt,
        Brush.verticalGradient(listOf(lerp(cap.top, Color.Black, 0.22f), lerp(cap.top, Color.Black, 0.55f)), y0, y1),
    )
    drawPath(skirt, Color(0xAA000000), style = Stroke(gap * 0.6f))
    val lit = if (down) lerp(cap.top, Color(0xFFFFD24D), 0.55f) else cap.top
    val top = shape(small * 0.13f, small * 0.06f, small * 0.2f, small * 0.1f, sunk)
    drawPath(
        top,
        Brush.verticalGradient(listOf(lerp(lit, Color.Black, 0.1f), lit, lerp(lit, Color.White, 0.16f)), y0, y1),
    )
    drawPath(top, lerp(lit, Color.White, 0.35f), style = Stroke(gap * 0.5f))
    drawLegend(key, unit, if (down) Color.Black else cap.ink, text, small, sunk, measurer)
}

/** A cursor key of the 664: a side of a square, cut slanting at both ends, COPY in the middle. */
private fun DrawScope.drawSide(key: PlacedKey, unit: Size, cap: Cap, down: Boolean, sunk: Float) {
    /** The point [out] from the middle, [along] the side. */
    fun point(out: Float, along: Float, up: Float = 0f) = Offset(
        (key.hubX + key.sideX * out - key.sideY * along) * unit.width,
        (key.hubY + key.sideY * out + key.sideX * along) * unit.height - up,
    )
    fun path(points: List<Offset>) = Path().apply { points.forEachIndexed { i, p -> if (i == 0) moveTo(p.x, p.y) else lineTo(p.x, p.y) } }
    fun quad(near: Float, far: Float, cut: Float, up: Float) =
        path(listOf(point(near, cut - near, up), point(far, cut - far, up), point(far, far - cut, up), point(near, near - cut, up)))
            .apply { close() }
    val small = minOf(unit.width, unit.height)
    val lift = small * 0.05f - sunk
    drawPath(quad(0.53f, 1.47f, 0.03f, 0f), lerp(cap.top, Color.Black, 0.42f))
    val lit = if (down) lerp(cap.top, Color(0xFFFFD24D), 0.55f) else cap.top
    val top = quad(0.62f, 1.33f, 0.1f, lift)
    drawPath(top, lit)
    drawPath(top, lerp(lit, Color.White, 0.35f), style = Stroke(small * 0.02f))
    drawPath(path(listOf(point(0.93f, -0.22f, lift), point(1.05f, 0f, lift), point(0.93f, 0.22f, lift))), cap.ink, style = Stroke(small * 0.05f))
}

/** The slanted f of the function keys. */
private val FUNCTION_PREFIX = AnnotatedString("f", SpanStyle(fontStyle = FontStyle.Italic))

private fun DrawScope.drawLegend(
    key: PlacedKey,
    unit: Size,
    ink: Color,
    text: String,
    small: Float,
    sunk: Float,
    measurer: TextMeasurer,
) {
    if (text.isEmpty()) return
    val lines = text.lines()
    val function = key.key.label.length == 2 && key.key.label[0] == 'f'
    val named = key.key.label.length > 1 && !function
    // (the big key's name is in its lower half, which is narrower)
    val left = (key.x + key.step) * unit.width
    val room = key.right * unit.width - left - small * 0.32f
    var px = small * if (named) 0.27f else if (lines.size > 1) 0.3f else 0.46f
    fun measure(size: Float) = measurer.measure(
        if (function && text.length > 1) FUNCTION_PREFIX + AnnotatedString(text.drop(1)) else AnnotatedString(text),
        TextStyle(
            color = ink,
            fontSize = size.toSp(),
            lineHeight = (size * 1.05f).toSp(),
            fontWeight = FontWeight.Medium,
            textAlign = TextAlign.Center,
        ),
        softWrap = false,
    )
    var drawn = measure(px)
    if (drawn.size.width > room) {
        px *= room / drawn.size.width
        drawn = measure(px)
    }
    val middle = (key.bottom - if (key.step > 0) 0.65f else key.height / 2) * unit.height - small * 0.08f + sunk
    drawText(
        drawn,
        topLeft = Offset(left + (key.right * unit.width - left - drawn.size.width) / 2, middle - drawn.size.height / 2),
    )
}

/**
 * What a keycap shows: the firmware's legend for a character key (the AZERTY one with the French
 * ROMs), the label of the table for the others (RETURN, the cursor keys...). A letter shows its
 * capital; another key its shifted character above the normal one, as on the CPC.
 */
fun keycapText(key: CpcKey, legends: Map<Int, Pair<String, String>>): String {
    if (key.label.length != 1) return key.label
    val (normal, shifted) = legends[key.number] ?: return key.label
    return when {
        // a letter key: Shift gives its capital (é is a letter, but its key's Shift gives 2)
        normal.length == 1 && normal[0].isLetter() && shifted == normal.uppercase() -> shifted
        normal == shifted -> normal
        else -> "$shifted\n$normal"
    }
}

/** The keyboard over the box given (the picture), in its lower part, the picture seen through. */
@Composable
fun CpcKeyboardOverlay(model: String, onKey: (Int, Boolean) -> Unit, modifier: Modifier = Modifier) {
    Box(modifier = modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            val height = minOf(maxHeight * 0.68f, maxWidth * (boardsOf(model).wide.run { height / width }) + 12.dp)
            CpcKeyboard(model, onKey, Modifier.fillMaxWidth().height(height).alpha(0.86f))
        }
    }
}
