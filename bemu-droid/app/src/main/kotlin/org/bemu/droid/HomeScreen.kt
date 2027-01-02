package org.bemu.droid

import android.graphics.BitmapFactory
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.text.DateFormat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File

/** What the home screen asks of the activity. */
interface HomeActions {
    /** As it was left, or started if it never ran. */
    fun resume(program: Program)
    /** Started again, its discs as the CPC wrote them, or, [original], as they were given. */
    fun restart(program: Program, original: Boolean)
    fun favourite(program: Program, favourite: Boolean)
    fun remove(program: Program)
    fun rename(program: Program, title: String)
    /** One touch away from the phone's home screen; null: its launcher takes none. */
    val pin: ((Program) -> Unit)?
    fun openFile()
    /** The catalogues, [shelf] first. */
    fun catalogues(shelf: Shelf)
    /** The sheet of [found], to start it from. */
    fun open(found: Found)
    /** [demos] shown one after the other; none: not any more. */
    fun show(demos: List<Found>)
    /** A CPC with nothing in it. */
    fun basic()
    fun settings()
}

/** Searched from this many programs on: fewer are all in sight. */
private const val SEARCH_FROM = 7

/**
 * What the home screen offers of the catalogues; [known]: the game of the list that a program is, if it is one.
 * [awaited]: the demos are to be shown one after the other, the first is not there yet.
 */
class Offer(
    val demos: List<Found>,
    val games: List<Found>,
    val catalogues: Catalogues,
    val known: (Program) -> Game? = { null },
    val awaited: Boolean = false,
)

/**
 * What the app opens on: the program left last, one touch away, what is [offer]ed, then all the
 * programs opened before. [busy]: something is being started.
 */
@Composable
fun HomeScreen(programs: List<Program>, busy: Boolean, actions: HomeActions, offer: Offer? = null) {
    var text by rememberSaveable { mutableStateOf("") }
    // (on a phone held sideways, the height is for the programs)
    val wide = LocalConfiguration.current.screenWidthDp >= 600
    var kind by rememberSaveable { mutableStateOf(Kind.ALL) }
    // (one of bemu's list is a game, wherever it comes from)
    val games = remember(programs, offer) { programs.associate { it.id to (it.game ?: (offer?.known?.invoke(it) != null).takeIf { game -> game }) } }
    val kinds = remember(programs, games) { if (programs.size >= SEARCH_FROM) Kind.of(programs) { games[it.id] } else emptyList() }
    val shownKind = kind.takeIf { it in kinds } ?: Kind.ALL
    val last = programs.firstOrNull()?.takeIf { Program.saved(it.auto) }
    Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background).safeDrawingPadding()) {
        LazyVerticalGrid(
            GridCells.Adaptive(150.dp),
            Modifier.fillMaxSize(),
            contentPadding = PaddingValues(16.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            "bemu",
                            Modifier.weight(1f),
                            style = MaterialTheme.typography.headlineMedium,
                            fontWeight = FontWeight.Bold,
                            color = MaterialTheme.colorScheme.primary,
                        )
                        if (wide) {
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { Ways(actions) }
                        }
                        TextButton(onClick = actions::settings) { Text(stringResource(R.string.settings)) }
                    }
                    last?.let { LastProgram(it, actions) }
                    if (!wide) FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) { Ways(actions) }
                    offer?.demos?.takeIf { it.isNotEmpty() }?.let {
                        HomeShelf(stringResource(R.string.latest_demos), it, offer.catalogues, actions::open, { actions.catalogues(Shelf.DEMOS) }) {
                            if (offer.awaited) CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                            TextButton(onClick = { actions.show(if (offer.awaited) emptyList() else it) }) {
                                Text(stringResource(if (offer.awaited) R.string.cancel else R.string.show_all))
                            }
                        }
                    }
                    offer?.games?.takeIf { it.isNotEmpty() }?.let {
                        HomeShelf(stringResource(R.string.games_to_play), it, offer.catalogues, actions::open, { actions.catalogues(Shelf.GAMES) })
                    }
                    if (offer != null && programs.isNotEmpty()) {
                        Text(
                            stringResource(R.string.your_programs),
                            Modifier.padding(top = 8.dp),
                            style = MaterialTheme.typography.titleMedium,
                            color = MaterialTheme.colorScheme.onSurface,
                        )
                    }
                    if (programs.size >= SEARCH_FROM) {
                        OutlinedTextField(
                            text,
                            onValueChange = { text = it },
                            Modifier.fillMaxWidth(),
                            label = { Text(stringResource(R.string.search)) },
                            singleLine = true,
                        )
                    }
                    if (kinds.isNotEmpty()) {
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            kinds.forEach { FilterChip(it == shownKind, onClick = { kind = it }, label = { Text(stringResource(it.label)) }) }
                        }
                    }
                    if (programs.isEmpty()) {
                        Text(
                            stringResource(R.string.library_empty),
                            Modifier.padding(vertical = 24.dp),
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
            val shown = Library.search(programs, if (programs.size >= SEARCH_FROM) text else "").filter { shownKind.has(it, games[it.id]) }
            items(shown, key = { it.id }) { ProgramCard(it, actions, offer) }
        }
        if (busy) {
            // (touches wait too)
            Box(Modifier.fillMaxSize().background(Color(0x99000000)).clickable(enabled = true) {}, contentAlignment = Alignment.Center) {
                CircularProgressIndicator()
            }
        }
    }
}

/** Where another program comes from. */
@Composable
private fun Ways(actions: HomeActions) {
    FilledTonalButton(onClick = actions::openFile) { Text(stringResource(R.string.open_file)) }
    FilledTonalButton(onClick = { actions.catalogues(Shelf.DEMOS) }) { Text(stringResource(R.string.catalogues)) }
    FilledTonalButton(onClick = actions::basic) { Text("BASIC") }
}

@Composable
private fun LastProgram(program: Program, actions: HomeActions) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(18.dp))
            .background(MaterialTheme.colorScheme.surfaceContainerHigh)
            .clickable { actions.resume(program) }
            .padding(12.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Picture(Program.picture(program.auto), program.title, Modifier.width(150.dp))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                program.title,
                style = MaterialTheme.typography.titleMedium,
                color = MaterialTheme.colorScheme.onSurface,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Button(onClick = { actions.resume(program) }) { Text(stringResource(R.string.resume)) }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun ProgramCard(program: Program, actions: HomeActions, offer: Offer?) {
    var menu by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf(false) }
    Column(
        Modifier
            .clip(RoundedCornerShape(14.dp))
            .background(MaterialTheme.colorScheme.surfaceContainerHigh)
            .combinedClickable(onLongClick = { menu = true }) { actions.resume(program) },
    ) {
        // (a game left in the menu of who cracked it would look like all the others)
        val game = remember(program, offer) { offer?.known?.invoke(program)?.id }
        val own by produceState(game?.let { Pictures.known(Games.SOURCE, it) }, game) {
            if (game != null && offer != null) value = Pictures.of(offer.catalogues, Games.SOURCE, game)
        }
        own?.let { Shot(it, Modifier.fillMaxWidth()) } ?: Picture(Program.picture(program.auto), program.title, Modifier.fillMaxWidth())
        Row(Modifier.padding(start = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(
                if (program.favourite) "★ ${program.title}" else program.title,
                Modifier.weight(1f),
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Box {
                val more = stringResource(R.string.more)
                TextButton(onClick = { menu = true }, Modifier.width(48.dp).semantics { contentDescription = more }) { Text("⋮") }
                DropdownMenu(menu, onDismissRequest = { menu = false }) {
                    @Composable
                    fun entry(label: Int, action: () -> Unit) = DropdownMenuItem(
                        text = { Text(stringResource(label)) },
                        onClick = {
                            menu = false
                            action()
                        },
                    )
                    val saved = Program.saved(program.auto)
                    if (saved) entry(R.string.resume) { actions.resume(program) }
                    entry(R.string.start_again) { actions.restart(program, original = false) }
                    if (saved) entry(R.string.start_original) { actions.restart(program, original = true) }
                    entry(if (program.favourite) R.string.favourite_not else R.string.favourite) {
                        actions.favourite(program, !program.favourite)
                    }
                    actions.pin?.let { pin -> entry(R.string.pin) { pin(program) } }
                    entry(R.string.rename) { renaming = true }
                    entry(R.string.remove) { removing = true }
                }
            }
        }
    }
    if (renaming) {
        var title by rememberSaveable { mutableStateOf(program.title) }
        val done = {
            renaming = false
            actions.rename(program, title)
        }
        AlertDialog(
            onDismissRequest = { renaming = false },
            title = { Text(stringResource(R.string.rename)) },
            text = {
                OutlinedTextField(
                    title,
                    onValueChange = { title = it },
                    Modifier.fillMaxWidth(),
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { done() }),
                )
            },
            confirmButton = { TextButton(onClick = done) { Text(stringResource(R.string.done)) } },
            dismissButton = { TextButton(onClick = { renaming = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    if (removing) {
        AlertDialog(
            onDismissRequest = { removing = false },
            title = { Text(stringResource(R.string.remove_title, program.title)) },
            text = { Text(stringResource(R.string.remove_text)) },
            confirmButton = {
                TextButton(onClick = {
                    removing = false
                    actions.remove(program)
                }) { Text(stringResource(R.string.remove)) }
            },
            dismissButton = { TextButton(onClick = { removing = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

/** The picture of a machine saved; before there is one, the title on the blue of a CPC switched on. */
@Composable
private fun Picture(file: File, title: String, modifier: Modifier) {
    val image by produceState<ImageBitmap?>(null, file, file.lastModified()) {
        value = withContext(Dispatchers.IO) { BitmapFactory.decodeFile(file.path)?.asImageBitmap() }
    }
    val shape = modifier.aspectRatio(4f / 3f).clip(RoundedCornerShape(10.dp))
    image?.let { Image(it, contentDescription = null, shape, contentScale = ContentScale.FillBounds) }
        ?: Box(
            shape.background(Brush.verticalGradient(listOf(Color(0xFF1B1B8C), Color(0xFF0B0B4A)))).padding(8.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                title,
                color = Color(0xFFFFF04D),
                fontFamily = FontFamily.Monospace,
                style = MaterialTheme.typography.labelMedium,
                textAlign = TextAlign.Center,
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
            )
        }
}

/**
 * The places [program] is saved in. [saving]: one is chosen to save in (one used asks first);
 * otherwise one to go back to.
 */
@Composable
fun SlotsDialog(program: Program, saving: Boolean, onSlot: (Int) -> Unit, onClose: () -> Unit) {
    var replaced by remember { mutableStateOf<Int?>(null) }
    val slots = (1..Program.SLOTS).filter { saving || Program.saved(program.slot(it)) }
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text(stringResource(if (saving) R.string.save_title else R.string.load_title)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (slots.isEmpty()) Text(stringResource(R.string.no_save))
                slots.forEach { number ->
                    val folder = program.slot(number)
                    val used = Program.saved(folder)
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(12.dp))
                            .background(MaterialTheme.colorScheme.surfaceContainerHighest)
                            .clickable { if (saving && used) replaced = number else onSlot(number) }
                            .padding(8.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Picture(Program.picture(folder), "$number", Modifier.width(88.dp))
                        Text(
                            if (used) "$number · ${DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT, LocalContext.current.resources.spoken()).format(Program.savedAt(folder))}"
                            else stringResource(R.string.slot_free, number),
                        )
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onClose) { Text(stringResource(R.string.cancel)) } },
    )
    replaced?.let { number ->
        AlertDialog(
            onDismissRequest = { replaced = null },
            title = { Text(stringResource(R.string.replace_title, number)) },
            confirmButton = {
                TextButton(onClick = {
                    replaced = null
                    onSlot(number)
                }) { Text(stringResource(R.string.replace)) }
            },
            dismissButton = { TextButton(onClick = { replaced = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}
