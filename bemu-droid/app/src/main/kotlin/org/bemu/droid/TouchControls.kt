package org.bemu.droid

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.min
import androidx.compose.ui.unit.sp

/** The stick, the fire buttons and the keys of [layout] over the game, as dim as [alpha]; those of a GX4000's pad if [gx]. */
@Composable
fun TouchControls(
    layout: ControlLayout,
    joystick: JoystickState,
    onKey: (Int, Boolean) -> Unit,
    alpha: Float,
    modifier: Modifier = Modifier,
    gx: Boolean = false,
) {
    BoxWithConstraints(modifier.fillMaxSize().alpha(alpha)) {
        val sizes = ControlSizes(min(maxWidth, maxHeight))
        At(layout.stick, sizes.stick, maxWidth, maxHeight) {
            Stick(onDirections = joystick::directions, modifier = Modifier.fillMaxSize(), gx = gx)
        }
        At(layout.fire, sizes.fire, maxWidth, maxHeight) {
            FireButton("1", onHeld = { joystick.fire(Joystick.FIRE2, it) }, modifier = Modifier.fillMaxSize(), gx = gx)
        }
        At(layout.fire2, sizes.fire, maxWidth, maxHeight) {
            FireButton("2", onHeld = { joystick.fire(Joystick.FIRE1, it) }, modifier = Modifier.fillMaxSize(), gx = gx)
        }
        layout.keys.forEach { key ->
            At(key.spot, sizes.key, maxWidth, maxHeight) {
                KeyPad(LocalContext.current.resources.keyName(key.label), onHeld = { onKey(key.number, it) }, modifier = Modifier.fillMaxSize())
            }
        }
    }
}

/** The normal sizes of the controls on a screen whose smaller side is [side]. */
private class ControlSizes(side: Dp) {
    val stick = (side * 0.42f).coerceIn(110.dp, 220.dp)
    val fire = (side * 0.19f).coerceIn(56.dp, 104.dp)
    val key = (side * 0.13f).coerceIn(44.dp, 72.dp)

    fun of(id: Int) = when (id) {
        ControlLayout.STICK -> stick
        ControlLayout.FIRE, ControlLayout.FIRE_2 -> fire
        else -> key
    }
}

/** [content] in a square of [size] times the spot's scale, its middle at [spot], kept on the screen. */
@Composable
private fun At(spot: Spot, size: Dp, width: Dp, height: Dp, content: @Composable () -> Unit) {
    val side = size * spot.scale
    Box(
        Modifier
            .offset(
                x = (width * spot.x - side / 2).coerceIn(0.dp, (width - side).coerceAtLeast(0.dp)),
                y = (height * spot.y - side / 2).coerceIn(0.dp, (height - side).coerceAtLeast(0.dp)),
            )
            .size(side),
    ) { content() }
}

/** A key of the CPC over the game: held while touched. */
@Composable
private fun KeyPad(label: String, onHeld: (Boolean) -> Unit, modifier: Modifier) {
    val feedback = touchFeedback()
    val told by rememberUpdatedState(onHeld)
    var held by remember { mutableStateOf(false) }
    Box(
        modifier
            .drawBehind { drawKeyPad(held) }
            .pointerInput(Unit) {
                detectTapGestures(onPress = {
                    held = true
                    feedback()
                    told(true)
                    tryAwaitRelease()
                    held = false
                    told(false)
                })
            },
        contentAlignment = Alignment.Center,
    ) {
        KeyPadLabel(label, held)
    }
}

/** A dark keycap, its top smaller than its foot. */
private fun DrawScope.drawKeyPad(held: Boolean) {
    val side = size.minDimension
    val plastic = if (held) Color(0xFFFFCA4F) else Color(0xFF34363E)
    fun cap(inset: Float, lift: Float, radius: Float, top: Color, bottom: Color) = drawRoundRect(
        Brush.verticalGradient(listOf(top, bottom)),
        Offset(inset * side, inset * side - lift * side),
        Size(size.width - 2 * inset * side, size.height - 2 * inset * side),
        CornerRadius(radius * side),
    )
    val lift = if (held) 0.01f else 0.05f
    cap(0f, 0f, 0.2f, Color(0x99C8CAD2), Color(0x99C8CAD2))
    cap(0.025f, 0f, 0.18f, lerp(plastic, Color.Black, 0.35f), lerp(plastic, Color.Black, 0.65f))
    cap(0.11f, lift, 0.14f, lerp(plastic, Color.White, 0.35f), lerp(plastic, Color.White, 0.1f))
    cap(0.125f, lift, 0.13f, lerp(plastic, Color.White, 0.12f), plastic)
}

@Composable
private fun KeyPadLabel(label: String, held: Boolean) = Text(
    label,
    color = if (held) Color.Black else Color(0xFFEDEDE6),
    fontSize = if (label.length > 2) 10.sp else 17.sp,
    fontWeight = FontWeight.Bold,
    maxLines = 1,
)

/**
 * The same controls to be placed: dragged, made smaller or bigger, keys added and removed. Each
 * change is told at once by [onLayout]; [default] is what "Defaults" puts back.
 */
@Composable
fun ControlsEditor(layout: ControlLayout, default: ControlLayout, onLayout: (ControlLayout) -> Unit, onDone: () -> Unit, gx: Boolean = false) {
    val now by rememberUpdatedState(layout)
    var selected by remember { mutableIntStateOf(ControlLayout.STICK) }
    var adding by remember { mutableStateOf(false) }
    BoxWithConstraints(Modifier.fillMaxSize().background(Color(0x88000000))) {
        val sizes = ControlSizes(min(maxWidth, maxHeight))
        val ids = listOf(ControlLayout.STICK, ControlLayout.FIRE, ControlLayout.FIRE_2) +
            layout.keys.indices.map { ControlLayout.KEY + it }
        val width = constraints.maxWidth.toFloat().coerceAtLeast(1f)
        val height = constraints.maxHeight.toFloat().coerceAtLeast(1f)
        ids.forEach { id ->
            val spot = layout.spot(id) ?: return@forEach
            At(spot, sizes.of(id), maxWidth, maxHeight) {
                Box(
                    Modifier
                        .fillMaxSize()
                        .drawBehind {
                            when (id) {
                                ControlLayout.STICK -> if (gx) drawCross(0) else drawStick(Offset.Zero, 0)
                                ControlLayout.FIRE -> drawFire(fireColour("1"), false, gx)
                                ControlLayout.FIRE_2 -> drawFire(fireColour("2"), false, gx)
                                else -> drawKeyPad(false)
                            }
                        }
                        .background(if (id == selected) Color(0x33FFCA4F) else Color.Transparent, RoundedCornerShape(16.dp))
                        .border(2.dp, if (id == selected) Color(0xFFFFCA4F) else Color(0x66FFFFFF), RoundedCornerShape(16.dp))
                        .pointerInput(id) { detectTapGestures(onPress = { selected = id }) }
                        .pointerInput(id, width, height) {
                            detectDragGestures(onDragStart = { selected = id }) { change, by ->
                                change.consume()
                                now.spot(id)?.let { onLayout(now.with(id, it.moved(by.x / width, by.y / height))) }
                            }
                        },
                    contentAlignment = Alignment.Center,
                ) {
                    when (id) {
                        ControlLayout.STICK -> {}
                        ControlLayout.FIRE -> FireLabel("1", false)
                        ControlLayout.FIRE_2 -> FireLabel("2", false)
                        else -> KeyPadLabel(LocalContext.current.resources.keyName(layout.keys[id - ControlLayout.KEY].label), false)
                    }
                }
            }
        }
        Column(
            Modifier
                .align(Alignment.TopCenter)
                .padding(8.dp)
                .background(Color(0xEE20202A), RoundedCornerShape(14.dp))
                .padding(8.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(stringResource(R.string.edit_hint), color = Color(0xFFCCCCCC), fontSize = 12.sp)
            FlowRow(horizontalArrangement = Arrangement.Center) {
                fun resize(by: Float) = layout.spot(selected)?.let { onLayout(layout.with(selected, it.resized(by))) }
                TextButton(onClick = { resize(1 / 1.15f) }) { Text(stringResource(R.string.smaller)) }
                TextButton(onClick = { resize(1.15f) }) { Text(stringResource(R.string.bigger)) }
                TextButton(onClick = { adding = true }) { Text(stringResource(R.string.add_key)) }
                TextButton(
                    enabled = selected >= ControlLayout.KEY,
                    onClick = {
                        onLayout(layout.without(selected))
                        selected = ControlLayout.STICK
                    },
                ) { Text(stringResource(R.string.remove_key)) }
                TextButton(onClick = {
                    onLayout(default)
                    selected = ControlLayout.STICK
                }) { Text(stringResource(R.string.defaults)) }
                TextButton(onClick = onDone) { Text(stringResource(R.string.done)) }
            }
        }
    }
    if (adding) {
        val legends = LocalKeyLegends.current
        AlertDialog(
            onDismissRequest = { adding = false },
            title = { Text(stringResource(R.string.add_key)) },
            confirmButton = { TextButton(onClick = { adding = false }) { Text(stringResource(R.string.cancel)) } },
            text = {
                FlowRow(
                    Modifier.verticalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    ALL_KEYS.forEach { key ->
                        // (one line: the character typed without Shift, or the capital of a letter)
                        val label = if (key.label.length > 1) key.label.replace('\n', ' ') else keycapText(key, legends).lines().last()
                        AssistChip(
                            onClick = {
                                adding = false
                                val more = layout.plusKey(label, key.number)
                                onLayout(more)
                                selected = ControlLayout.KEY + more.keys.indexOfFirst { it.number == key.number }
                            },
                            label = { Text(LocalContext.current.resources.keyName(label)) },
                        )
                    }
                }
            },
        )
    }
}
