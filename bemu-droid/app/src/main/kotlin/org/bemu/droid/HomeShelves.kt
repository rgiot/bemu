package org.bemu.droid

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.io.File
import java.util.concurrent.TimeUnit
import kotlin.random.Random

/** Something a catalogue has: what its sheet is asked with. */
data class Found(val shelf: Shelf, val source: String, val entry: Entry)

/** How many of each the home screen offers. */
private const val OFFERED = 12

/** How long the latest demos stay the latest: the sites are asked four times a day at most. */
private val FRESH = TimeUnit.HOURS.toMillis(6)

/**
 * The latest demos of the first catalogue that answers, kept in [file] as it gave them: there at
 * once the next time, and without a network. Slow: not for the main thread.
 */
class LatestDemos(
    private val file: File,
    /** Whether a catalogue can be asked: no key is missing. */
    private val open: (String) -> Boolean = { source -> parseForm(Native.catalogueFields(source)).value?.let { it.secret?.set != false } == true },
    /** What a catalogue answers when asked for nothing: its latest productions first. */
    private val ask: (String) -> String = { source -> Native.catalogueSearch(source, "{}", 0) },
) {
    /** Those of the last time. */
    fun kept(): List<Found> = try {
        val (source, json) = file.readText().split('\n', limit = 2)
        read(source, json)
    } catch (e: Exception) {
        emptyList()
    }

    /** Those of now; those of the last time if they are recent, or if no catalogue answers. */
    fun now(now: Long = System.currentTimeMillis()): List<Found> {
        val kept = kept()
        if (kept.isNotEmpty() && now - file.lastModified() in 0 until FRESH) return kept
        for ((source, _) in Shelf.DEMOS.sources) {
            if (!open(source)) continue
            val json = ask(source)
            val found = read(source, json)
            if (found.isEmpty()) continue
            try {
                file.writeText("$source\n$json")
                file.setLastModified(now)
            } catch (e: java.io.IOException) {
                // (asked again the next time)
            }
            return found
        }
        return kept
    }

    private fun read(source: String, json: String): List<Found> = parsePage(json).value?.entries.orEmpty()
        .filter { isWatched(Shelf.DEMOS, it.kind) }
        .take(OFFERED)
        .map { Found(Shelf.DEMOS, source, it) }
}

/** Games of bemu's list that are not in the library, others each [day]. */
fun Games.offered(programs: List<Program>, day: Long): List<Found> {
    val there = programs.mapNotNull(::of).toSet()
    // (in the day's order whatever the library has: one played is replaced, the others stay)
    return all.shuffled(Random(day))
        .filter { it !in there && it.files.isNotEmpty() }
        .take(OFFERED)
        .map { Found(Shelf.GAMES, Games.SOURCE, it.entry) }
}

/** [found] side by side under [title]: a touch opens one, or the whole shelf; [more]: what else to do with them. */
@Composable
fun HomeShelf(title: String, found: List<Found>, catalogues: Catalogues, onOpen: (Found) -> Unit, onAll: () -> Unit, more: @Composable () -> Unit = {}) {
    Column {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(title, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurface)
            more()
            TextButton(onClick = onAll) { Text(stringResource(R.string.see_all)) }
        }
        LazyRow(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            items(found, key = { "${it.source}/${it.entry.id}" }) { FoundCard(it, catalogues) { onOpen(it) } }
        }
    }
}

@Composable
private fun FoundCard(found: Found, catalogues: Catalogues, onClick: () -> Unit) {
    val (_, source, entry) = found
    val picture by produceState(Pictures.known(source, entry.id), found) { value = Pictures.of(catalogues, source, entry.id) }
    Column(
        Modifier
            .width(140.dp)
            .clip(RoundedCornerShape(14.dp))
            .background(MaterialTheme.colorScheme.surfaceContainerHigh)
            .clickable(onClick = onClick),
    ) {
        Shot(picture, Modifier.fillMaxWidth())
        Column(Modifier.padding(horizontal = 10.dp, vertical = 6.dp)) {
            Text(
                entry.title,
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                entry.authors,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
