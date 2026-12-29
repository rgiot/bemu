package org.bemu.droid

import android.content.res.Configuration
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.min
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView

/** What the screen's controls do: the activity's. */
interface Controls {
    val handle: Long
    fun open()
    /** The discs at hand for drive A: the next disc of a game, without restarting the CPC. */
    fun discs()
    fun reset()
    fun rotate()
    fun settings()
    fun catalogues()
    /** Whether a cartridge (CPR, XPR) is inserted: the joystick is then shown by default. */
    var cartridgeLoaded: Boolean
    /** Whether a finger on the picture moves a CPC mouse or aims the Gunstick (settings). */
    val mouse: Boolean
}

/**
 * The emulator's screen, laid out for the phone's orientation: in portrait the picture on top and
 * the joystick below it; in landscape the picture in the middle, the stick on its left and the fire
 * buttons on its right. The CPC keyboard, when asked for, is drawn over the picture, translucent.
 * The joystick is hidden by default: the user asks for it with the toolbar, as for the keyboard; a
 * cartridge (CPR, XPR) brings it back because a game is likely.
 */
@Composable
fun BemuScreen(controls: Controls) {
    val landscape = LocalConfiguration.current.orientation == Configuration.ORIENTATION_LANDSCAPE
    var keyboard by remember { mutableStateOf(false) }
    // Back closes the keyboard before it leaves the app
    BackHandler(enabled = keyboard) {
        keyboard = false
        Native.releaseKeys(controls.handle)
    }
    var joystickVisible by remember { mutableStateOf(false) }
    // a cartridge (a game) shows the joystick; the user can still hide it again
    LaunchedEffect(controls.cartridgeLoaded) {
        if (controls.cartridgeLoaded) joystickVisible = true
    }
    val joystick = remember { JoystickState { bits -> Native.joystick(controls.handle, bits) } }
    val onKey = { number: Int, down: Boolean -> Native.key(controls.handle, number, down) }

    val toolbar = @Composable { modifier: Modifier, vertical: Boolean ->
        Toolbar(
            keyboard = keyboard,
            joystick = joystickVisible,
            onKeyboard = {
                keyboard = !keyboard
                if (!keyboard) Native.releaseKeys(controls.handle)
            },
            onJoystick = {
                joystickVisible = !joystickVisible
                if (!joystickVisible) Native.releaseKeys(controls.handle)
            },
            onRotate = controls::rotate,
            controls = controls,
            vertical = vertical,
            modifier = modifier,
        )
    }

    Box(
        Modifier
            .fillMaxSize()
            .background(Color.Black)
            .safeDrawingPadding(),
    ) {
        if (landscape) {
            BoxWithConstraints(Modifier.fillMaxSize()) {
                // the picture takes full screen height and all remaining width (uniform scale inside);
                // side columns hold the toolbar+stick (left) and fire buttons (right)
                val side = ((maxWidth - maxHeight * 4f / 3f) / 2).coerceAtLeast(120.dp)
                Row(Modifier.fillMaxSize(), verticalAlignment = Alignment.CenterVertically) {
                    Column(
                        Modifier.width(side).fillMaxHeight().padding(8.dp),
                        verticalArrangement = Arrangement.SpaceBetween,
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        toolbar(Modifier, false)
                        if (joystickVisible) {
                            Stick(
                                onDirections = joystick::directions,
                                modifier = Modifier.widthIn(max = min(side - 16.dp, 220.dp)).fillMaxWidth(),
                            )
                        }
                    }
                    if (keyboard) {
                        Box(Modifier.weight(1f).fillMaxHeight()) {
                            EmulatorSurface(controls, Modifier.fillMaxSize())
                            CpcKeyboardOverlay(onKey = onKey, modifier = Modifier.fillMaxSize())
                        }
                    } else {
                        EmulatorSurface(controls, Modifier.weight(1f).fillMaxHeight())
                    }
                    Column(
                        Modifier.width(side).fillMaxHeight().padding(8.dp),
                        verticalArrangement = Arrangement.Bottom,
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        if (joystickVisible) {
                            FireButtons(joystick, min(side - 16.dp, 200.dp))
                        }
                    }
                }
            }
        } else {
            Column(Modifier.fillMaxSize()) {
                toolbar(Modifier.fillMaxWidth().padding(4.dp), false)
                // the picture takes full width and all remaining height when nothing is below it;
                // otherwise a 4:3 picture with the keyboard or joystick+fire buttons under it
                if (keyboard || joystickVisible) {
                    Box(Modifier.fillMaxWidth().aspectRatio(4f / 3f)) {
                        EmulatorSurface(controls, Modifier.fillMaxSize())
                    }
                } else {
                    EmulatorSurface(controls, Modifier.weight(1f).fillMaxWidth())
                }
                // the keyboard under the screen, in the room portrait leaves below the 4:3 picture;
                // else the joystick and fire buttons
                if (keyboard) {
                    CpcKeyboard(onKey = onKey, modifier = Modifier.fillMaxWidth().weight(1f).padding(4.dp))
                } else if (joystickVisible) {
                    Row(
                        Modifier.fillMaxWidth().weight(1f).padding(16.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        BoxWithConstraints(Modifier.weight(1f).fillMaxHeight(), contentAlignment = Alignment.CenterStart) {
                            Stick(
                                onDirections = joystick::directions,
                                modifier = Modifier.width(min(min(maxWidth, maxHeight), 240.dp)),
                            )
                        }
                        Spacer(Modifier.width(16.dp))
                        BoxWithConstraints(Modifier.weight(0.8f).fillMaxHeight(), contentAlignment = Alignment.Center) {
                            FireButtons(joystick, min(min(maxWidth, maxHeight * 1.4f), 200.dp))
                        }
                    }
                }
            }
        }
    }
}

/**
 * The main fire button and the second one, above and right of it (as a thumb reaches them). The
 * main one is the CPC's Fire 2 (line 9 bit 4): the button of a one-button joystick (pin 6), the
 * fire games read, and the "1" of Amstrad Diagnostics.
 */
@Composable
private fun FireButtons(joystick: JoystickState, size: Dp) {
    val button = size * 0.48f
    Box(Modifier.width(size).height(size)) {
        FireButton(
            "1",
            onHeld = { joystick.fire(Joystick.FIRE2, it) },
            modifier = Modifier.width(button).align(Alignment.BottomStart),
        )
        FireButton(
            "2",
            onHeld = { joystick.fire(Joystick.FIRE1, it) },
            modifier = Modifier.width(button).align(Alignment.TopEnd),
        )
    }
}

@Composable
private fun Toolbar(
    keyboard: Boolean,
    joystick: Boolean,
    onKeyboard: () -> Unit,
    onJoystick: () -> Unit,
    onRotate: () -> Unit,
    controls: Controls,
    vertical: Boolean,
    modifier: Modifier,
) {
    val buttons = @Composable {
        ToolButton("Open", onClick = controls::open)
        ToolButton("Discs", onClick = controls::discs)
        ToolButton("Keyboard", selected = keyboard, onClick = onKeyboard)
        ToolButton("Joystick", selected = joystick, onClick = onJoystick)
        ToolButton("Rotate", onClick = onRotate)
        ToolButton("Reset", onClick = controls::reset)
        ToolButton("Catalogues", onClick = controls::catalogues)
        ToolButton("⚙", onClick = controls::settings)
    }
    if (vertical) {
        Column(modifier, verticalArrangement = Arrangement.spacedBy(6.dp)) { buttons() }
    } else {
        // in landscape the side column is narrow: two lines of buttons
        androidx.compose.foundation.layout.FlowRow(
            modifier,
            horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) { buttons() }
    }
}

@Composable
private fun ToolButton(label: String, selected: Boolean = false, onClick: () -> Unit) {
    Box(
        Modifier
            .background(if (selected) Color(0xCCFFD24D) else Color(0x44FFFFFF), RoundedCornerShape(6.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 6.dp),
    ) {
        Text(
            label,
            color = if (selected) Color.Black else Color.White,
            fontSize = 13.sp,
            fontWeight = FontWeight.Medium,
        )
    }
}

/**
 * The surface the emulator draws in (from its own thread, in Rust). With a CPC mouse (or the
 * Gunstick) plugged, a finger on it moves the mouse (and aims the gun) and a tap clicks (fires).
 */
@Composable
private fun EmulatorSurface(controls: Controls, modifier: Modifier) {
    val handle = controls.handle
    Box(modifier) {
        AndroidView(
            modifier = Modifier.fillMaxSize(),
            factory = { context ->
                SurfaceView(context).apply {
                    holder.addCallback(object : SurfaceHolder.Callback {
                        override fun surfaceCreated(holder: SurfaceHolder) {
                            Native.setSurface(handle, holder.surface)
                        }

                        override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
                            Native.resize(handle, width, height)
                        }

                        override fun surfaceDestroyed(holder: SurfaceHolder) {
                            Native.setSurface(handle, null)
                        }
                    })
                }
            },
        )
        if (controls.mouse) {
            Box(Modifier.fillMaxSize().pointerInput(handle) { touchMouse(handle) })
        }
    }
}

/** A tap no longer and no further than this is a click. */
private const val TAP_MILLIS = 300L

/**
 * One finger's gestures on the surface to the CPC's mouse, in the surface's pixels: its moves, and
 * a short tap that hardly moved as a click (the left button), where it touched.
 */
private suspend fun PointerInputScope.touchMouse(handle: Long) {
    awaitEachGesture {
        val down = awaitFirstDown()
        down.consume()
        var last = down.position
        var travelled = 0f
        Native.pointer(handle, last.x, last.y, 0f, 0f, false)
        var up = down.uptimeMillis
        while (true) {
            val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
            change.consume()
            val by = change.position - last
            travelled += by.getDistance()
            Native.pointer(handle, change.position.x, change.position.y, by.x, by.y, false)
            last = change.position
            if (!change.pressed) {
                up = change.uptimeMillis
                break
            }
        }
        if (up - down.uptimeMillis <= TAP_MILLIS && travelled <= viewConfiguration.touchSlop) {
            Native.pointer(handle, last.x, last.y, 0f, 0f, true)
        }
    }
}
