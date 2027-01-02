package org.bemu.droid

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Rect
import android.util.Log
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.graphics.drawable.IconCompat

/**
 * The programs of the library one touch away from the phone's home screen: the last ones under the
 * app's icon held, and those the user puts beside it.
 */
object Shortcuts {
    private const val ACTION = "org.bemu.droid.PLAY"
    private const val PROGRAM = "program"

    /** How many are under the app's icon: launchers show four. */
    private const val LAST = 4

    /** The side of an icon: 108 dp of the sharpest screens there are, of which the launcher shows the middle. */
    private const val SIDE = 324

    /** The program [intent] asks for ([Program.id]); null: none. An id is only hexadecimal: another app's path is none. */
    fun program(intent: Intent?): String? =
        intent?.takeIf { it.action == ACTION }?.getStringExtra(PROGRAM)?.takeIf(::isId)

    fun isId(id: String) = id.matches(Regex("[0-9a-f]{32}"))

    fun canPin(context: Context) = ShortcutManagerCompat.isRequestPinShortcutSupported(context)

    /** [programs], the last opened first, under the app's icon. Reads their pictures: not for the main thread. */
    fun last(context: Context, programs: List<Program>, picture: (Program) -> Bitmap?) = quietly {
        val shortcuts = programs.take(LAST.coerceAtMost(ShortcutManagerCompat.getMaxShortcutCountPerActivity(context)))
            .mapIndexed { rank, program -> shortcut(context, program, picture(program)).setRank(rank).build() }
        ShortcutManagerCompat.setDynamicShortcuts(context, shortcuts)
    }

    /** [program] on the phone's home screen, where the user says. */
    fun pin(context: Context, program: Program, picture: Bitmap?) = quietly {
        ShortcutManagerCompat.requestPinShortcut(context, shortcut(context, program, picture).build(), null)
    }

    /** Those of [program], which is no more in the library, say so. */
    fun removed(context: Context, program: Program) = quietly {
        ShortcutManagerCompat.disableShortcuts(context, listOf(program.id), context.getString(R.string.program_gone))
    }

    /** What [program] showed when it was left. */
    fun left(program: Program): Bitmap? = BitmapFactory.decodeFile(Program.picture(program.auto).path)

    private fun shortcut(context: Context, program: Program, picture: Bitmap?): ShortcutInfoCompat.Builder {
        val icon = picture?.let { IconCompat.createWithAdaptiveBitmap(square(it)) } ?: IconCompat.createWithResource(context, R.mipmap.ic_launcher)
        return ShortcutInfoCompat.Builder(context, program.id)
            .setShortLabel(program.title)
            .setIcon(icon)
            .setIntent(Intent(ACTION, null, context, MainActivity::class.java).putExtra(PROGRAM, program.id))
    }

    /** The middle of [picture], a screen of 4 by 3 whatever its pixels are. */
    private fun square(picture: Bitmap): Bitmap {
        val side = Bitmap.createBitmap(SIDE, SIDE, Bitmap.Config.ARGB_8888)
        val cut = picture.width / 8
        Canvas(side).drawBitmap(picture, Rect(cut, 0, picture.width - cut, picture.height), Rect(0, 0, SIDE, SIDE), Paint(Paint.FILTER_BITMAP_FLAG))
        return side
    }

    /** (a launcher may refuse: the app goes on without) */
    private fun quietly(what: () -> Unit) = try {
        what()
    } catch (e: Exception) {
        Log.w("bemu", "shortcuts: $e")
        Unit
    }
}
