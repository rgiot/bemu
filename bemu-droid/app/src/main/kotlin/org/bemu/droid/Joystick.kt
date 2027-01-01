package org.bemu.droid

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.hypot
import kotlin.math.min

/** The joystick's bits, as the emulator reads them ([Native.joystick]). */
object Joystick {
    const val UP = 1
    const val DOWN = 2
    const val LEFT = 4
    const val RIGHT = 8
    /** Fire 1, line 9 bit 5. */
    const val FIRE1 = 16
    /** Fire 2, line 9 bit 4: the button of a one-button joystick. */
    const val FIRE2 = 32
    const val DIRECTIONS = UP or DOWN or LEFT or RIGHT
}

/** The bits of a stick pushed by ([dx], [dy]) of a [radius]: 8 directions, a dead zone in the middle. */
fun stickBits(dx: Float, dy: Float, radius: Float): Int {
    if (hypot(dx, dy) < radius * 0.25f) return 0
    // eight sectors of 45°, from the right, clockwise (y goes down)
    val sector = ((Math.toDegrees(atan2(dy, dx).toDouble()) + 360 + 22.5) % 360 / 45).toInt()
    return when (sector) {
        0 -> Joystick.RIGHT
        1 -> Joystick.RIGHT or Joystick.DOWN
        2 -> Joystick.DOWN
        3 -> Joystick.DOWN or Joystick.LEFT
        4 -> Joystick.LEFT
        5 -> Joystick.LEFT or Joystick.UP
        6 -> Joystick.UP
        else -> Joystick.UP or Joystick.RIGHT
    }
}

/** A stick: a thumb dragged from where it touches; [onDirections] gets the direction bits. */
@Composable
fun Stick(onDirections: (Int) -> Unit, modifier: Modifier = Modifier) {
    val feedback = touchFeedback()
    var knob by remember { mutableStateOf(Offset.Zero) }
    var bits by remember { mutableStateOf(0) }
    Canvas(
        modifier = modifier
            .aspectRatio(1f)
            .pointerInput(Unit) {
                awaitPointerEventScope {
                    while (true) {
                        val event = awaitPointerEvent()
                        val change = event.changes.firstOrNull { it.pressed }
                        val center = Offset(size.width / 2f, size.height / 2f)
                        val radius = min(size.width, size.height) / 2f
                        val newBits = if (change == null || event.type == PointerEventType.Release && event.changes.none { it.pressed }) {
                            knob = Offset.Zero
                            0
                        } else {
                            val d = change.position - center
                            val length = hypot(d.x, d.y)
                            knob = if (length > radius) d * (radius / length) else d
                            change.consume()
                            stickBits(d.x, d.y, radius)
                        }
                        if (newBits != bits) {
                            if (newBits != 0) feedback()
                            bits = newBits
                            onDirections(newBits)
                        }
                    }
                }
            },
    ) { drawStick(knob, bits) }
}

private val RUBBER = Color(0xFF34363E)
private val HOLE = Color(0xFF15161A)
private val ACCENT = Color(0xFFFFCA4F)

private fun Color.light(by: Float) = lerp(this, if (by < 0) Color.Black else Color.White, abs(by))

/** What is hollow is darker at its top, what stands out lighter: the light comes from above. */
private fun DrawScope.disc(top: Color, bottom: Color, radius: Float, middle: Offset) =
    drawCircle(Brush.verticalGradient(listOf(top, bottom), middle.y - radius, middle.y + radius), radius, middle)

/** The analogue stick of a game pad, its thumb at [knob] from the middle, the directions of [bits] lit. */
fun DrawScope.drawStick(knob: Offset, bits: Int) {
    val radius = min(size.width, size.height) / 2f
    drawCircle(Color(0xB0202228), radius * 0.98f)
    drawCircle(Color(0x99C8CAD2), radius * 0.98f, style = Stroke(radius * 0.025f))
    disc(Color(0xE0000000), Color(0xB0101014), radius * 0.72f, center)
    listOf(Joystick.RIGHT, Joystick.DOWN, Joystick.LEFT, Joystick.UP).forEachIndexed { quarter, bit ->
        rotate(quarter * 90f) {
            val tip = center + Offset(radius * 0.92f, 0f)
            val arrow = Path().apply {
                moveTo(tip.x, tip.y)
                lineTo(tip.x - radius * 0.1f, tip.y - radius * 0.1f)
                lineTo(tip.x - radius * 0.1f, tip.y + radius * 0.1f)
                close()
            }
            drawPath(arrow, if (bits and bit != 0) ACCENT else Color(0x99FFFFFF))
        }
    }
    val cap = radius * 0.5f
    val at = center + knob * 0.42f
    drawLine(HOLE.light(0.08f), center, center + knob * 0.3f, radius * 0.4f, StrokeCap.Round)
    drawCircle(Color(0x80000000), cap, at + Offset(0f, cap * 0.16f))
    disc(RUBBER.light(0.4f), RUBBER.light(-0.2f), cap, at)
    disc(RUBBER.light(0.06f), RUBBER.light(-0.25f), cap * 0.95f, at)
    // (grooves around the rim)
    repeat(40) { step ->
        rotate(step * 9f, at) {
            drawLine(HOLE, at + Offset(cap * 0.82f, 0f), at + Offset(cap * 0.93f, 0f), cap * 0.035f)
        }
    }
    disc(RUBBER.light(-0.45f), RUBBER.light(0.12f), cap * 0.74f, at)
    if (bits != 0) drawCircle(ACCENT, cap * 0.78f, at, style = Stroke(cap * 0.05f))
}

/** A round button of a game pad, its plastic [colour] while it is [held]. */
fun DrawScope.drawFire(colour: Color, held: Boolean) {
    val radius = min(size.width, size.height) / 2f
    drawCircle(Color(0xC0101014), radius * 0.98f)
    drawCircle(Color(0x99C8CAD2), radius * 0.96f, style = Stroke(radius * 0.05f))
    val plastic = if (held) colour else lerp(RUBBER, colour, 0.16f)
    val cap = radius * 0.82f
    val at = center - Offset(0f, if (held) 0f else radius * 0.07f)
    drawCircle(plastic.light(-0.55f), cap, center + Offset(0f, radius * 0.05f))
    disc(plastic.light(0.45f), plastic.light(0.05f), cap, at)
    disc(plastic.light(0.16f), plastic.light(-0.14f), cap * 0.94f, at)
}

/** The colour of a fire button: the first one red, the second one green. */
fun fireColour(label: String) = if (label == "1") Color(0xFFFF5C50) else Color(0xFF58D678)

/** What is printed on a fire button. */
@Composable
fun FireLabel(label: String, held: Boolean) =
    Text(label, color = if (held) HOLE else fireColour(label), fontSize = 24.sp, fontWeight = FontWeight.Bold)

/** A fire button: held while touched. */
@Composable
fun FireButton(label: String, onHeld: (Boolean) -> Unit, modifier: Modifier = Modifier) {
    val feedback = touchFeedback()
    var held by remember { mutableStateOf(false) }
    Box(
        modifier = modifier
            .aspectRatio(1f)
            .drawBehind { drawFire(fireColour(label), held) }
            .pointerInput(Unit) {
                detectTapGestures(onPress = {
                    held = true
                    feedback()
                    onHeld(true)
                    tryAwaitRelease()
                    held = false
                    onHeld(false)
                })
            },
        contentAlignment = Alignment.Center,
    ) {
        FireLabel(label, held)
    }
}

/** The joystick's state, the stick's and the buttons' bits put together for the emulator. */
class JoystickState(private val send: (Int) -> Unit) {
    private var directions = 0
    private var fire = 0

    /** Nothing held any more; told only if something was (a gamepad may hold its own). */
    fun release() {
        if (directions or fire == 0) return
        directions = 0
        fire = 0
        send(0)
    }

    fun directions(bits: Int) {
        directions = bits and Joystick.DIRECTIONS
        send(directions or fire)
    }

    fun fire(bit: Int, held: Boolean) {
        fire = if (held) fire or bit else fire and bit.inv()
        send(directions or fire)
    }
}
