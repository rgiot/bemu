package org.bemu.droid

import android.view.KeyEvent

/** What a button of a gamepad does. */
sealed class PadAction {
    /** A direction or a fire button ([Joystick]), while held. */
    data class Joy(val bit: Int) : PadAction()

    /** A key of the CPC (the firmware's number), while held. */
    data class Key(val number: Int) : PadAction()

    /** The CPC runs fast while held. */
    data object Fast : PadAction()

    /** The CPC goes back in time while held. */
    data object Rewind : PadAction()

    /** The panel opened or closed. */
    data object Panel : PadAction()
}

/**
 * The action of a gamepad's button: A, the main one, is Fire 2 (the button of a one-button
 * joystick); X, Y, Start and L1 are the keys games ask for most (space, escape, return and 1).
 */
fun padAction(keyCode: Int): PadAction? = when (keyCode) {
    KeyEvent.KEYCODE_DPAD_UP -> PadAction.Joy(Joystick.UP)
    KeyEvent.KEYCODE_DPAD_DOWN -> PadAction.Joy(Joystick.DOWN)
    KeyEvent.KEYCODE_DPAD_LEFT -> PadAction.Joy(Joystick.LEFT)
    KeyEvent.KEYCODE_DPAD_RIGHT -> PadAction.Joy(Joystick.RIGHT)
    KeyEvent.KEYCODE_BUTTON_A -> PadAction.Joy(Joystick.FIRE2)
    KeyEvent.KEYCODE_BUTTON_B -> PadAction.Joy(Joystick.FIRE1)
    KeyEvent.KEYCODE_BUTTON_X -> PadAction.Key(Keys.SPACE)
    KeyEvent.KEYCODE_BUTTON_Y -> PadAction.Key(Keys.ESCAPE)
    KeyEvent.KEYCODE_BUTTON_START -> PadAction.Key(Keys.RETURN)
    KeyEvent.KEYCODE_BUTTON_L1 -> PadAction.Key(Keys.ONE)
    KeyEvent.KEYCODE_BUTTON_R1 -> PadAction.Fast
    KeyEvent.KEYCODE_BUTTON_L2 -> PadAction.Rewind
    KeyEvent.KEYCODE_BUTTON_SELECT, KeyEvent.KEYCODE_BUTTON_MODE -> PadAction.Panel
    else -> null
}

/**
 * The directions of an analogue stick at ([x], [y]) and of a hat (the d-pad of many pads) at
 * ([hatX], [hatY]), each from -1 to 1. The stick's dead zone is wide: a worn stick does not come
 * back to its middle.
 */
fun axisBits(x: Float, y: Float, hatX: Float, hatY: Float): Int =
    stickBits(x, y, 1.4f) or stickBits(hatX, hatY, 1f)

/**
 * What is held of the gamepads: the first one used is the first joystick's, the second one the other's,
 * any more the first's too. [there]: whether a gamepad (Android's number for it) is still connected;
 * the place of one that left is free.
 */
class Gamepads(private val there: (Int) -> Boolean) {
    private class Pad(val player: Int) {
        var buttons = 0
        var stick = 0
    }

    private val pads = mutableMapOf<Int, Pad>()

    private fun pad(device: Int): Pad = pads.getOrPut(device) {
        pads.keys.retainAll { there(it) }
        Pad((0 until PLAYERS).firstOrNull { player -> pads.values.none { it.player == player } } ?: 0)
    }

    /** The player the gamepad [device] is of, from 0. */
    fun player(device: Int): Int = pad(device).player

    /** Whether [device] was not used yet. */
    fun isNew(device: Int): Boolean = device !in pads

    /** The button [bit] of [device] held or let go. */
    fun button(device: Int, bit: Int, down: Boolean) {
        val pad = pad(device)
        pad.buttons = if (down) pad.buttons or bit else pad.buttons and bit.inv()
    }

    /** The stick and the hat of [device] give these directions; whether it is something new. */
    fun stick(device: Int, bits: Int): Boolean {
        val pad = pad(device)
        if (pad.stick == bits) return false
        pad.stick = bits
        return true
    }

    /** The joystick's bits [player] holds. */
    fun held(player: Int): Int = pads.values.filter { it.player == player }.fold(0) { bits, pad -> bits or pad.buttons or pad.stick }

    fun letGo() = pads.values.forEach {
        it.buttons = 0
        it.stick = 0
    }

    companion object {
        /** A CPC has two joysticks. */
        const val PLAYERS = 2
    }
}
