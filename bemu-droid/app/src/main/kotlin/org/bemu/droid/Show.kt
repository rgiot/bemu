package org.bemu.droid

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope

/** A file a catalogue gave, and what it says of it. */
class Ready(val name: String, val bytes: ByteArray, val about: About)

/** The file of [found], the first that comes without a question; null: none does. Slow: not for the main thread. */
fun Catalogues.file(found: Found): Ready? {
    val sheet = sheet(found.source, found.entry.id).value ?: return null
    for (link in sheet.links.take(FILES_TRIED)) {
        val file = resolve(found.source, link) as? Followed.File ?: continue
        val bytes = Native.catalogueTake(file.token) ?: continue
        return Ready(file.name, bytes, About(found.entry.title, isWatched(found.shelf, found.entry.kind), modelFor(sheet.platforms)))
    }
    return null
}

private const val FILES_TRIED = 3

/**
 * [demos] shown one after the other, then from the first again, until it is cancelled. Each is
 * [fetch]ed while the one before is shown; one that cannot be, or that does not [start], is left out.
 */
class Show(
    private val demos: List<Found>,
    private val fetch: suspend (Found) -> Ready?,
    private val start: suspend (Found, Ready) -> Boolean,
    /** Returns once the demo shown was seen long enough, or [skipped]. */
    private val watch: suspend (Show) -> Unit,
) {
    /** The demo shown; null: the first is awaited. */
    var shown by mutableStateOf<Found?>(null)
        private set

    /** The next demo is wanted now. */
    var skipped by mutableStateOf(false)
        private set

    fun skip() {
        skipped = true
    }

    /** Returns when there is nothing (more) to show. */
    suspend fun run() = coroutineScope {
        val left = demos.toMutableList()
        var at = 0
        var next = left.firstOrNull()?.let { async { fetch(it) } }
        while (next != null) {
            val demo = left[at]
            val ready = next.await()
            val starts = ready != null && start(demo, ready)
            if (starts) at++ else left.removeAt(at)
            if (at >= left.size) at = 0
            next = left.getOrNull(at)?.let { async { fetch(it) } }
            if (starts) {
                shown = demo
                skipped = false
                watch(this@Show)
            }
        }
    }
}
