package org.bemu.droid

import androidx.compose.foundation.Canvas
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath

/**
 * A CTM644, the colour monitor of the CPC, around the picture on a screen held in landscape. Drawn
 * from a photograph: a box with sharp corners, a thin lip, a deep hood that slopes down to the tube
 * from its four sides, the tube with its bulging edges; under a groove, the strip of the name and of
 * the power switch. No light on it. [screen] is the tube (4:3). The height of the hood is less than
 * the real one's, for the picture to stay big.
 */
data class Bezel(val screen: Rect, val cabinet: Rect) {
    companion object {
        private const val ABOVE = 0.055f
        private const val BELOW = 0.105f
        private const val SIDE = 0.15f

        /** In [width] x [height]; null when it would be wider than that (a tablet, a folded phone). */
        fun fit(width: Float, height: Float): Bezel? {
            val high = height * (1 - ABOVE - BELOW)
            val wide = high * 4 / 3
            val left = (width - wide) / 2
            val side = left.coerceAtMost(height * SIDE)
            if (side < height * ABOVE) return null
            return Bezel(Rect(Offset(left, height * ABOVE), Size(wide, high)), Rect(left - side, 0f, left + wide + side, height))
        }
    }
}

private val LIP = Color(0xFF45454A)
private val STRIP = Color(0xFF34343A)
private val GROOVE = Color(0xFF121214)

/** The monitor of [bezel] over the picture, its tube left clear. */
@Composable
fun MonitorBezel(bezel: Bezel, modifier: Modifier) = Canvas(modifier) { drawMonitor(bezel) }

/**
 * The edge of a tube of 1985: round corners, edges that bulge, all within [screen] but for [by]
 * more on each side.
 */
private fun tube(screen: Rect, by: Float): Path {
    val around = screen.inflate(by)
    val bulge = around.height * 0.022f
    val corner = around.height * 0.075f
    val (left, top) = around.topLeft + Offset(bulge, bulge)
    val (right, bottom) = around.bottomRight - Offset(bulge, bulge)
    // (a quadratic goes half way to its control point)
    return Path().apply {
        moveTo(left + corner, top)
        quadraticTo(around.center.x, top - 2 * bulge, right - corner, top)
        quadraticTo(right, top, right, top + corner)
        quadraticTo(right + 2 * bulge, around.center.y, right, bottom - corner)
        quadraticTo(right, bottom, right - corner, bottom)
        quadraticTo(around.center.x, bottom + 2 * bulge, left + corner, bottom)
        quadraticTo(left, bottom, left, bottom - corner)
        quadraticTo(left - 2 * bulge, around.center.y, left, top + corner)
        quadraticTo(left, top, left + corner, top)
        close()
    }
}

private fun DrawScope.drawMonitor(bezel: Bezel) {
    val (screen, cabinet) = bezel
    val unit = cabinet.height / 100
    val strip = cabinet.bottom - 6.6f * unit
    // the mouth of the hood, and its floor around the tube
    val mouth = Rect(cabinet.left + 2.6f * unit, cabinet.top + 1.8f * unit, cabinet.right - 2.6f * unit, strip - 1.2f * unit)
    val floor = Rect(screen.left - 2.4f * unit, screen.top - 1f * unit, screen.right + 2.4f * unit, screen.bottom + 1f * unit)
    clipPath(tube(screen, 0f), ClipOp.Difference) {
        drawRect(LIP, cabinet.topLeft, cabinet.size)
        drawRect(Color(0xFF6A6A70), cabinet.topLeft, Size(cabinet.width, 0.5f * unit))
        drawRect(GROOVE.copy(alpha = 0.5f), cabinet.topLeft, cabinet.size, style = Stroke(0.4f * unit))
        // the four slopes of the hood, joined at its corners: the light comes from above
        slope(mouth.topLeft, mouth.topRight, floor.topRight, floor.topLeft, Color(0xFF101013), Color(0xFF18181B))
        slope(mouth.topLeft, mouth.bottomLeft, floor.bottomLeft, floor.topLeft, Color(0xFF28282C), Color(0xFF161619))
        slope(mouth.topRight, mouth.bottomRight, floor.bottomRight, floor.topRight, Color(0xFF28282C), Color(0xFF161619))
        slope(mouth.bottomLeft, mouth.bottomRight, floor.bottomRight, floor.bottomLeft, Color(0xFF3A3A3F), Color(0xFF232327))
        drawRect(Color(0xFF141417), floor.topLeft, floor.size)
        drawPath(tube(screen, 0.9f * unit), Color(0xFF050506))
        drawStrip(strip, cabinet, unit)
    }
    // the glass, in the shade of the hood
    drawPath(tube(screen, -0.2f * unit), Color.Black.copy(alpha = 0.35f), style = Stroke(0.7f * unit))
}

/** A side of the hood, from its mouth ([a] to [b]) to its floor ([c], [d]). */
private fun DrawScope.slope(a: Offset, b: Offset, c: Offset, d: Offset, outside: Color, inside: Color) {
    val path = Path().apply {
        moveTo(a.x, a.y)
        lineTo(b.x, b.y)
        lineTo(c.x, c.y)
        lineTo(d.x, d.y)
        close()
    }
    val from = (a + b) / 2f
    val to = (c + d) / 2f
    val across = if (a.y == b.y) Offset(0f, to.y - from.y) else Offset(to.x - from.x, 0f)
    drawPath(path, Brush.linearGradient(listOf(outside, inside), from, from + across))
    drawLine(Color.Black.copy(alpha = 0.45f), a, d, strokeWidth = 1f)
    drawLine(Color.Black.copy(alpha = 0.45f), b, c, strokeWidth = 1f)
}

/** Under the groove: a plate for the name, and the panel of the power switch. */
private fun DrawScope.drawStrip(top: Float, cabinet: Rect, unit: Float) {
    drawRect(STRIP, Offset(cabinet.left, top), Size(cabinet.width, cabinet.bottom - top))
    drawRect(GROOVE, Offset(cabinet.left, top - 0.25f * unit), Size(cabinet.width, 0.5f * unit))
    drawRect(Color(0xFF55555B), Offset(cabinet.left, top + 0.25f * unit), Size(cabinet.width, 0.25f * unit))
    val middle = (top + cabinet.bottom) / 2
    // what is printed is too small to be read: two grey lines, the name and the model
    drawRoundRect(Color(0xFF9A9AA0), Offset(cabinet.left + 7 * unit, middle - 1.3f * unit), Size(13 * unit, 2.6f * unit), CornerRadius(0.3f * unit), style = Stroke(0.35f * unit))
    drawRect(Color(0xFF77777D), Offset(cabinet.left + 29 * unit, middle - 0.3f * unit), Size(8.5f * unit, 0.6f * unit))
    val panel = cabinet.right - 9.5f * unit
    drawRect(GROOVE, Offset(panel, top), Size(0.4f * unit, cabinet.bottom - top))
    val button = Size(2.6f * unit, 2.4f * unit)
    val at = Offset(panel + 3.4f * unit, middle - 0.7f * unit)
    drawRect(Color(0xFF8A8A90), at - Offset(0f, 1.2f * unit), Size(button.width, 0.35f * unit))
    drawRect(Color(0xFF0B0B0D), at, button)
    drawRect(Color(0xFF26262A), at + Offset(0.3f * unit, 0.3f * unit), Size(button.width - 0.6f * unit, button.height - 1f * unit))
}
