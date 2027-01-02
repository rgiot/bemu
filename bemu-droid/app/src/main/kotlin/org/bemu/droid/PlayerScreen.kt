package org.bemu.droid

import android.content.res.Configuration
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.delay

/** What the playing screen shows over the picture. */
data class PlayerView(
    val settings: Settings,
    val running: Running,
    /** The joystick is wanted on the screen (not for a demo that is watched). */
    val joystick: Boolean = true,
    /** The CPC's keyboard is there. */
    val keyboard: Boolean = false,
    /** The touch controls are being placed. */
    val editing: Boolean = false,
    /** A gamepad is in hand: no stick on the screen. */
    val gamepad: Boolean = false,
    /** How many times a CPC's speed, while it runs fast ("" at first); null at the normal speed. */
    val fast: String? = null,
    /** What is known of the program, which has keys of its own. */
    val game: Game? = null,
    /** How long the video being made is, in seconds; null: none is. */
    val film: Int? = null,
    /** The demo shown, when they follow one another. */
    val show: Entry? = null,
    /** The next one is awaited. */
    val skipped: Boolean = false,
)

/** What the playing screen asks of the activity. */
interface PlayerActions {
    fun panel()
    fun showKeyboard()
    fun hideKeyboard()
    fun joystick(bits: Int)
    fun key(number: Int, down: Boolean)
    fun normalSpeed()
    /** The video ended, and shared. */
    fun film()
    /** The next demo, of those shown one after the other. */
    fun nextDemo()
    fun layout(landscape: Boolean, layout: ControlLayout)
    fun controlsPlaced()
    /** A finger on the screen: the gamepad was put down. */
    fun touched()
}

/** How long the controls stay lit after a touch. */
private const val LIT_MILLIS = 4000L

/** How long a demo that starts says its name. */
private const val NAMED_MILLIS = 10_000L

/**
 * The program and nothing else: the picture as big as it can be, the touch controls over it, and
 * two small buttons, the keyboard and the panel. Left alone, the controls dim; without a stick on
 * the screen (a demo watched, a gamepad in hand) the buttons go too, until the screen is touched.
 * [picture] is the surface the emulator draws in.
 */
@Composable
fun PlayerScreen(view: PlayerView, actions: PlayerActions, picture: @Composable (Modifier) -> Unit) {
    val landscape = LocalConfiguration.current.orientation == Configuration.ORIENTATION_LANDSCAPE
    val stick = view.joystick && !view.gamepad && !view.keyboard && !view.editing
    val layout = if (landscape) view.settings.landscape else view.settings.portrait
    val joystick = remember { JoystickState(actions::joystick) }
    val (model, console) = view.running

    // (gone while a thumb was on it, it would stay pushed)
    LaunchedEffect(stick) { if (!stick) joystick.release() }

    var touches by remember { mutableIntStateOf(0) }
    var lit by remember { mutableStateOf(true) }
    LaunchedEffect(touches) {
        lit = true
        delay(LIT_MILLIS)
        lit = false
    }
    val alpha by animateFloatAsState(if (lit) 1f else if (stick || view.keyboard) 0.4f else 0f, label = "controls")

    BoxWithConstraints(
        Modifier
            .fillMaxSize()
            .background(Color.Black)
            .pointerInput(Unit) {
                awaitEachGesture {
                    // (seen, not taken: the touch is for what is under it)
                    awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                    touches++
                    actions.touched()
                }
            }
            .safeDrawingPadding(),
    ) {
        // in portrait the picture is above the hands when there is something to hold (one call: the
        // surface is not made again when the keyboard comes)
        val above = !landscape && (stick || view.keyboard || view.editing)
        val bezel = if (landscape && view.settings.bezel && view.settings.monitor != "raw") {
            Bezel.fit(constraints.maxWidth.toFloat(), constraints.maxHeight.toFloat())
        } else {
            null
        }
        picture(
            when {
                above -> Modifier.fillMaxWidth().aspectRatio(4f / 3f)
                bezel != null -> with(LocalDensity.current) {
                    Modifier.offset(bezel.screen.left.toDp(), bezel.screen.top.toDp()).size(bezel.screen.width.toDp(), bezel.screen.height.toDp())
                }
                else -> Modifier.fillMaxSize()
            },
        )
        bezel?.let { MonitorBezel(it, Modifier.fillMaxSize()) }
        if (view.keyboard && landscape) {
            CpcKeyboardOverlay(model, onKey = actions::key, modifier = Modifier.fillMaxSize())
        } else if (view.keyboard) {
            Column(Modifier.fillMaxSize()) {
                Spacer(Modifier.fillMaxWidth().aspectRatio(4f / 3f))
                CpcKeyboard(model, onKey = actions::key, modifier = Modifier.fillMaxWidth().weight(1f).padding(4.dp))
            }
        }
        if (stick) TouchControls(layout, joystick, actions::key, alpha, gx = view.running.gxPad)
        if (view.editing) {
            ControlsEditor(
                layout = layout,
                default = (if (landscape) ControlLayout.LANDSCAPE else ControlLayout.PORTRAIT).let { view.game?.on(it, landscape) ?: it },
                onLayout = { actions.layout(landscape, it) },
                onDone = actions::controlsPlaced,
                gx = view.running.gxPad,
            )
        } else if (alpha > 0f) {
            Column(Modifier.fillMaxWidth()) {
                // under the picture where there is room
                if (above && !view.keyboard) Spacer(Modifier.fillMaxWidth().aspectRatio(4f / 3f))
                Row(
                    Modifier.align(Alignment.End).padding(8.dp).alpha(alpha),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    // (also with a gamepad in hand: the button is on the console)
                    if (console) PauseButton(onHeld = { actions.key(Keys.P, it) })
                    RoundButton(
                        stringResource(R.string.keyboard),
                        onClick = { if (view.keyboard) actions.hideKeyboard() else actions.showKeyboard() },
                    ) { drawKeyboard(if (view.keyboard) Color(0xFFFFD24D) else Color.White) }
                    RoundButton(stringResource(R.string.menu), onClick = actions::panel) { drawMenu() }
                }
            }
        }
        Row(Modifier.align(Alignment.TopCenter).padding(8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            view.film?.let { Pill(stringResource(R.string.film_length, Film.length(it)), Color(0xDDB3261E), Color.White, actions::film) }
            view.fast?.let { speed ->
                Pill(stringResource(R.string.fast_speed, speed.ifEmpty { "…" }), Color(0xDDFFD24D), Color.Black, actions::normalSpeed)
            }
            if (view.show != null && (alpha > 0f || view.skipped)) {
                Pill(stringResource(if (view.skipped) R.string.next_demo_awaited else R.string.next_demo) + " ›", Color(0xDD202028), Color.White, actions::nextDemo)
            }
        }
        view.show?.let { demo ->
            var named by remember { mutableStateOf(true) }
            LaunchedEffect(demo) {
                named = true
                delay(NAMED_MILLIS)
                named = false
            }
            if (named && !view.keyboard) {
                Column(Modifier.align(Alignment.BottomStart).padding(16.dp).background(Color(0xAA000000), RoundedCornerShape(10.dp)).padding(horizontal = 14.dp, vertical = 8.dp)) {
                    Text(demo.title, color = Color.White, fontSize = 20.sp)
                    if (demo.authors.isNotEmpty()) Text(demo.authors, color = Color(0xFFCCCCCC), fontSize = 14.sp)
                }
            }
        }
    }
}

/** What goes on over the picture, which a touch ends. */
@Composable
private fun Pill(text: String, back: Color, color: Color, onClick: () -> Unit) = Text(
    text,
    color = color,
    fontSize = 14.sp,
    modifier = Modifier
        .background(back, CircleShape)
        .clickable(onClick = onClick)
        .padding(horizontal = 14.dp, vertical = 8.dp),
)

/** The pause button of a GX4000, held while touched. */
@Composable
fun PauseButton(onHeld: (Boolean) -> Unit) {
    val feedback = touchFeedback()
    val told by rememberUpdatedState(onHeld)
    var held by remember { mutableStateOf(false) }
    val what = stringResource(R.string.pause)
    Canvas(
        Modifier
            .size(56.dp, 44.dp)
            .semantics { contentDescription = what }
            .pointerInput(Unit) {
                detectTapGestures(onPress = {
                    held = true
                    feedback()
                    told(true)
                    try {
                        tryAwaitRelease()
                    } finally {
                        held = false
                        told(false)
                    }
                })
            },
    ) { drawPause(held) }
}

@Composable
private fun RoundButton(what: String, onClick: () -> Unit, draw: DrawScope.() -> Unit) {
    Box(
        Modifier
            .size(44.dp)
            .background(Color(0x77202028), CircleShape)
            .clickable(onClick = onClick)
            .semantics { contentDescription = what },
        contentAlignment = Alignment.Center,
    ) { Canvas(Modifier.size(22.dp), onDraw = draw) }
}

private fun DrawScope.drawMenu() {
    for (line in 0 until 3) {
        val y = size.height * (0.2f + 0.3f * line)
        drawLine(Color.White, Offset(size.width * 0.08f, y), Offset(size.width * 0.92f, y), strokeWidth = size.height * 0.1f)
    }
}

private fun DrawScope.drawKeyboard(color: Color) {
    val key = size.width * 0.2f
    for (row in 0 until 2) {
        for (column in 0 until 4) {
            drawRoundRect(
                color,
                Offset(size.width * (0.04f + 0.245f * column), size.height * (0.16f + 0.25f * row)),
                Size(key, size.height * 0.18f),
                CornerRadius(key * 0.2f),
            )
        }
    }
    drawRoundRect(color, Offset(size.width * 0.2f, size.height * 0.66f), Size(size.width * 0.6f, size.height * 0.18f), CornerRadius(key * 0.2f))
}

/**
 * The surface the emulator draws in (from its own thread, in Rust). With a CPC mouse (or the
 * Gunstick) plugged, a finger on it moves the mouse (and aims the gun) and a tap clicks (fires).
 */
@Composable
fun EmulatorSurface(handle: Long, mouse: Boolean, modifier: Modifier) {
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
        if (mouse) {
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
