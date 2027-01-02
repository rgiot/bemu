package org.bemu.droid

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.SystemClock
import android.net.Uri
import android.util.LruCache
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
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
import androidx.compose.material3.FilterChip
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext

/** Opens a web page in the browser (http and https only). */
private fun openInBrowser(context: Context, url: String) {
    if (!url.startsWith("http://") && !url.startsWith("https://")) return
    try {
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    } catch (e: Exception) {
        Toast.makeText(context, url, Toast.LENGTH_LONG).show()
    }
}

/**
 * The pictures of the results. The lists have none: a result's sheet is asked for its own, two at a
 * time, those on the screen only (a hobbyist's web site answers). Kept while the app lives.
 */
object Pictures {
    /** [until]: when it is asked for again. */
    private class Shown(val bitmap: Bitmap?, val until: Long = Long.MAX_VALUE)

    /** How long before what failed is asked for again (there was no network, or the site does not answer). */
    private const val AGAIN = 60_000L

    private val kept = LruCache<String, Shown>(80)
    private val turns = Semaphore(2)

    fun known(source: String, id: String): Bitmap? = kept.get("$source/$id")?.bitmap

    suspend fun of(catalogues: Catalogues, source: String, id: String): Bitmap? {
        val key = "$source/$id"
        kept.get(key)?.takeIf { SystemClock.elapsedRealtime() < it.until }?.let { return it.bitmap }
        // (a list that flies by asks for nothing)
        delay(350)
        return turns.withPermit {
            withContext(Dispatchers.IO) {
                val sheet = catalogues.sheet(source, id).value
                val bitmap = sheet?.screenshot?.let { picture(catalogues, source, it, 320) }
                val none = sheet != null && sheet.screenshot == null
                kept.put(key, if (bitmap != null || none) Shown(bitmap) else Shown(null, SystemClock.elapsedRealtime() + AGAIN))
                bitmap
            }
        }
    }

    /** The picture at [url], no bigger than it takes to be [wide] pixels. */
    fun picture(catalogues: Catalogues, source: String, url: String, wide: Int): Bitmap? {
        val bytes = catalogues.image(source, url) ?: return null
        val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)
        options.inSampleSize = (options.outWidth / wide).coerceAtLeast(1).takeHighestOneBit()
        options.inJustDecodeBounds = false
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)
    }
}

/**
 * What the online catalogues are asked and what they answer. Everything is asked of the native side
 * (rust/src/catalogues.rs), off the main thread; an answer to a question that is not the last one
 * asked is dropped.
 */
private class Finder(private val scope: CoroutineScope, val catalogues: Catalogues) {
    var shelf by mutableStateOf(Shelf.DEMOS)
        private set
    var source by mutableStateOf("")
        private set
    var form by mutableStateOf<Form?>(null)
        private set
    var text by mutableStateOf("")
    var values by mutableStateOf<Map<String, String>>(emptyMap())
    var entries by mutableStateOf<List<Entry>>(emptyList())
        private set
    var more by mutableStateOf(false)
        private set
    var searching by mutableStateOf(false)
        private set
    var error by mutableStateOf("")
    private var page = 0
    private var asked by mutableIntStateOf(0)

    fun open(shelf: Shelf) {
        this.shelf = shelf
        open(shelf.sources.first().first, orNext = true)
    }

    /** [source] asked what it has; [orNext]: the one after it instead when it needs a key the user never gave. */
    fun open(source: String, orNext: Boolean = false) {
        val id = ++asked
        this.source = source
        form = null
        values = emptyMap()
        entries = emptyList()
        more = false
        error = ""
        searching = true
        scope.launch {
            val answer = withContext(Dispatchers.IO) { catalogues.form(source) }
            if (id != asked) return@launch
            val next = shelf.sources.getOrNull(shelf.sources.indexOfFirst { it.first == source } + 1)
            if (orNext && next != null && answer.value?.secret?.set == false) return@launch open(next.first)
            form = answer.value
            values = answer.value?.fields.orEmpty().filter { it.choice }.associate { it.key to it.choices.firstOrNull()?.first.orEmpty() }
            search()
        }
    }

    fun search() {
        entries = emptyList()
        ask(0)
    }

    fun more() {
        if (more && !searching) ask(page + 1)
    }

    private fun ask(number: Int) {
        val id = ++asked
        val source = source
        val (text, values) = text to values
        searching = true
        error = ""
        scope.launch {
            val answer = withContext(Dispatchers.IO) { catalogues.search(source, text, values, number) }
            if (id != asked) return@launch
            searching = false
            val found = answer.value
            if (found == null) {
                error = answer.error
                // (not asked again and again by a list at its end)
                more = false
                return@launch
            }
            page = found.number
            more = found.more && found.entries.isNotEmpty()
            entries = (entries + found.entries).distinctBy { it.id }
        }
    }

    fun saveKey(secret: SecretForm, key: String) {
        scope.launch {
            val failed = withContext(Dispatchers.IO) { Native.catalogueSetSecret(secret.name, key) }
            if (failed != null) error = failed else open(source)
        }
    }
}

/** The sheet of [found], chosen elsewhere than in the lists: see [CatalogueScreen]. */
@Composable
fun FoundScreen(found: Found, games: Games, onFile: (String, ByteArray, About) -> String, onClose: () -> Unit) {
    val catalogues = remember { Catalogues(games) }
    BackHandler(onBack = onClose)
    Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background).clickable(enabled = false) {}.safeDrawingPadding()) {
        SheetPage(catalogues, found.source, found.shelf, found.entry, onFile, onBack = onClose, onDone = onClose)
    }
}

/**
 * Demos and games found online, [shelf] first: a list with pictures, then the sheet of one, with a button that
 * runs it. [onFile] gives a downloaded file to the emulator (off the main thread) and returns the
 * answer of [Native.load].
 */
@Composable
fun CatalogueScreen(shelf: Shelf, games: Games, onFile: (String, ByteArray, About) -> String, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    val finder = remember { Finder(scope, Catalogues(games)) }
    LaunchedEffect(finder) { finder.open(shelf) }
    var selected by remember { mutableStateOf<Entry?>(null) }
    BackHandler { if (selected != null) selected = null else onClose() }
    Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background).clickable(enabled = false) {}.safeDrawingPadding().imePadding()) {
        // (the list stays where it was under the sheet)
        Results(finder, onOpen = { selected = it }, onClose)
        selected?.let { entry ->
            Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background).clickable(enabled = false) {}) {
                SheetPage(finder.catalogues, finder.source, finder.shelf, entry, onFile, onBack = { selected = null }, onDone = onClose)
            }
        }
    }
}

@Composable
private fun Results(finder: Finder, onOpen: (Entry) -> Unit, onClose: () -> Unit) {
    val focus = LocalFocusManager.current
    val words = LocalContext.current.resources
    val wide = LocalConfiguration.current.screenWidthDp >= 600
    fun search() {
        focus.clearFocus()
        finder.search()
    }
    @Composable
    fun Search(modifier: Modifier) = OutlinedTextField(
        finder.text,
        onValueChange = { finder.text = it },
        modifier,
        placeholder = { Text(stringResource(R.string.search)) },
        trailingIcon = { TextButton(onClick = ::search) { Text("OK") } },
        singleLine = true,
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onSearch = { search() }),
    )
    Column(Modifier.fillMaxSize()) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TextButton(onClick = onClose) { Text("‹ " + stringResource(R.string.back)) }
            Shelf.entries.forEach { shelf ->
                FilterChip(finder.shelf == shelf, onClick = { finder.open(shelf) }, label = { Text(stringResource(shelf.label)) })
            }
            if (wide) Search(Modifier.weight(1f))
        }
        if (!wide) Search(Modifier.fillMaxWidth().padding(horizontal = 16.dp))
        Row(
            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Choose(finder.shelf.sources, finder.source) { finder.open(it) }
            finder.form?.fields.orEmpty().forEach { field ->
                val value = finder.values[field.key].orEmpty()
                if (field.choice) {
                    Choose(field.choices.map { it.first to words.word(it.second) }, value, words.word(field.label)) {
                        finder.values += field.key to it
                        search()
                    }
                } else {
                    OutlinedTextField(
                        value,
                        onValueChange = { finder.values += field.key to it },
                        Modifier.width(120.dp),
                        label = { Text(words.word(field.label)) },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                        keyboardActions = KeyboardActions(onSearch = { search() }),
                    )
                }
            }
        }
        if (finder.searching) LinearProgressIndicator(Modifier.fillMaxWidth())
        val secret = finder.form?.secret
        when {
            finder.error.startsWith(NEEDS_KEY) && secret != null -> KeyForm(words.reason(finder.error), secret, finder::saveKey)
            finder.error.isNotEmpty() -> Failure(words.reason(finder.error))
            !finder.searching && finder.entries.isEmpty() && finder.form != null ->
                Text(stringResource(R.string.nothing_found), Modifier.padding(16.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        // (from the top again for another question)
        val list = remember(finder.source, finder.entries.firstOrNull()) { LazyGridState() }
        LazyVerticalGrid(
            GridCells.Adaptive(320.dp),
            Modifier.weight(1f),
            state = list,
            contentPadding = PaddingValues(12.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            itemsIndexed(finder.entries, key = { _, entry -> entry.id }) { index, entry ->
                // the next page comes before the end is reached
                if (index == finder.entries.size - 5 || index == finder.entries.size - 1) LaunchedEffect(finder.entries.size) { finder.more() }
                Result(finder.catalogues, finder.source, entry) { onOpen(entry) }
            }
        }
    }
}

/** One of [choices] (a value, its label), in a menu. */
@Composable
private fun Choose(choices: List<Pair<String, String>>, chosen: String, what: String = "", onChoice: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    val label = choices.firstOrNull { it.first == chosen }?.second ?: chosen
    Box {
        FilterChip(
            selected = what.isNotEmpty() && chosen != choices.firstOrNull()?.first,
            onClick = { open = true },
            label = { Text((if (what.isEmpty()) label else stringResource(R.string.field_value, what, label)) + " ▾") },
        )
        DropdownMenu(open, onDismissRequest = { open = false }) {
            choices.forEach { (value, text) ->
                DropdownMenuItem(
                    text = { Text(text) },
                    onClick = {
                        open = false
                        if (value != chosen) onChoice(value)
                    },
                )
            }
        }
    }
}

@Composable
private fun Result(catalogues: Catalogues, source: String, entry: Entry, onClick: () -> Unit) {
    val words = LocalContext.current.resources
    val colors = MaterialTheme.colorScheme
    val picture by produceState(Pictures.known(source, entry.id), source, entry.id) { value = Pictures.of(catalogues, source, entry.id) }
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(colors.surfaceContainerHigh)
            .clickable(onClick = onClick)
            .padding(8.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Shot(picture, Modifier.width(104.dp))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                entry.title,
                style = MaterialTheme.typography.titleMedium,
                color = colors.onSurface,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            if (entry.authors.isNotEmpty()) {
                Text(
                    entry.authors,
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Text(
                listOf(words.kind(entry.kind), words.date(entry.date)).filter { it.isNotEmpty() }.joinToString(" · "),
                style = MaterialTheme.typography.bodySmall,
                color = colors.primary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/** A picture of a CPC's screen; the blue of an empty one before it is there, or if there is none. */
@Composable
fun Shot(picture: Bitmap?, modifier: Modifier) {
    val shape = modifier.aspectRatio(4f / 3f).clip(RoundedCornerShape(8.dp)).background(Color(0xFF12124A))
    Box(shape) {
        picture?.let {
            Image(it.asImageBitmap(), contentDescription = null, Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
        }
    }
}

@Composable
private fun Failure(error: String) = Text(error, Modifier.padding(16.dp), color = MaterialTheme.colorScheme.error)

/** The key a catalogue needs, asked for. */
@Composable
private fun KeyForm(why: String, secret: SecretForm, onKey: (SecretForm, String) -> Unit) {
    val context = LocalContext.current
    var key by remember { mutableStateOf("") }
    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(why, color = MaterialTheme.colorScheme.onSurfaceVariant)
        OutlinedTextField(
            key,
            onValueChange = { key = it },
            Modifier.fillMaxWidth(),
            label = { Text(stringResource(R.string.api_key)) },
            singleLine = true,
            visualTransformation = PasswordVisualTransformation(),
        )
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = { onKey(secret, key) }, enabled = key.isNotBlank()) { Text(stringResource(R.string.save)) }
            if (secret.helpUrl.isNotEmpty()) {
                TextButton(onClick = { openInBrowser(context, secret.helpUrl) }) { Text(stringResource(R.string.get_key)) }
            }
        }
    }
}

/** All that is known of [entry], and the button that runs it. [onDone]: it runs. */
@Composable
private fun SheetPage(
    catalogues: Catalogues,
    source: String,
    shelf: Shelf,
    entry: Entry,
    onFile: (String, ByteArray, About) -> String,
    onBack: () -> Unit,
    onDone: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var sheet by remember { mutableStateOf<Sheet?>(null) }
    var picture by remember { mutableStateOf(Pictures.known(source, entry.id)) }
    var error by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(true) }
    var others by remember { mutableStateOf(false) }
    var captcha by remember { mutableStateOf<Followed.Captcha?>(null) }
    var webPage by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(entry) {
        val answer = withContext(Dispatchers.IO) { catalogues.sheet(source, entry.id) }
        busy = false
        sheet = answer.value
        error = answer.error
        val url = answer.value?.screenshot ?: return@LaunchedEffect
        withContext(Dispatchers.IO) { Pictures.picture(catalogues, source, url, 800) }?.let { picture = it }
    }

    /** What a link gave: the file goes in the emulator, a captcha is asked, a page is offered. */
    suspend fun handle(followed: Followed) {
        when (followed) {
            is Followed.File -> {
                val about = About(entry.title, isWatched(shelf, entry.kind), modelFor(sheet?.platforms.orEmpty()))
                val answer = withContext(Dispatchers.IO) {
                    val bytes = Native.catalogueTake(followed.token)
                    if (bytes == null) "error:unreadable or too big" else onFile(followed.name, bytes, about)
                }
                if (answer.startsWith("error:")) error = answer.removePrefix("error:") else onDone()
            }
            is Followed.Captcha -> captcha = followed
            is Followed.WebPage -> webPage = followed.url
            is Followed.Failed -> error = followed.error
        }
    }

    fun ask(question: () -> Followed) {
        busy = true
        error = ""
        scope.launch {
            handle(withContext(Dispatchers.IO) { question() })
            busy = false
        }
    }

    fun follow(link: Link) = ask { catalogues.resolve(source, link) }

    val colors = MaterialTheme.colorScheme
    val words = LocalContext.current.resources
    @Composable
    fun Words() {
        Text(sheet?.title ?: entry.title, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold, color = colors.onSurface)
        val authors = sheet?.authors?.joinToString(", ") ?: entry.authors
        if (authors.isNotEmpty()) Text(authors, style = MaterialTheme.typography.titleMedium, color = colors.onSurfaceVariant)
        val facts = sheet?.let { listOf(words.kind(it.kind), words.date(it.date), it.platforms.joinToString(", ")) } ?: listOf(words.kind(entry.kind), words.date(entry.date))
        Text(facts.filter { it.isNotEmpty() }.joinToString(" · "), color = colors.primary)
        val links = sheet?.links.orEmpty()
        when {
            busy -> CircularProgressIndicator()
            links.isNotEmpty() -> Button(onClick = { follow(links.first()) }, Modifier.fillMaxWidth()) {
                Text(stringResource(if (isWatched(shelf, entry.kind)) R.string.watch else R.string.play), style = MaterialTheme.typography.titleMedium)
            }
            sheet != null -> Text(stringResource(R.string.no_download), color = colors.onSurfaceVariant)
        }
        if (error.isNotEmpty()) Text(words.reason(error), color = colors.error)
        if (links.size > 1 && !busy) {
            TextButton(onClick = { others = !others }) {
                Text(stringResource(R.string.other_files, links.size - 1) + if (others) " ▴" else " ▾")
            }
            if (others) links.drop(1).forEach { link -> TextButton(onClick = { follow(link) }) { Text(link.name) } }
        }
        sheet?.description?.takeIf { it.isNotEmpty() }?.let {
            Text(words.notes(it), style = MaterialTheme.typography.bodyMedium, color = colors.onSurfaceVariant)
        }
    }
    Column(Modifier.fillMaxSize()) {
        TextButton(onClick = onBack, Modifier.padding(horizontal = 12.dp, vertical = 4.dp)) { Text("‹ " + stringResource(R.string.back)) }
        if (LocalConfiguration.current.screenWidthDp >= 600) {
            Row(Modifier.fillMaxSize().padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(20.dp)) {
                Shot(picture, Modifier.weight(1f))
                Column(
                    Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(bottom = 16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) { Words() }
            }
        } else {
            Column(
                Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Shot(picture, Modifier.fillMaxWidth())
                Words()
            }
        }
    }

    captcha?.let { pending ->
        CaptchaDialog(
            pending,
            onAnswer = {
                captcha = null
                ask { parseFollowed(Native.catalogueAnswer(source, pending.state, it)) }
            },
            onDismiss = { captcha = null },
        )
    }
    webPage?.let { url ->
        val context = LocalContext.current
        AlertDialog(
            onDismissRequest = { webPage = null },
            title = { Text(stringResource(R.string.web_page)) },
            text = { Text(stringResource(R.string.web_page_text, url)) },
            confirmButton = {
                TextButton(onClick = {
                    webPage = null
                    openInBrowser(context, url)
                }) { Text(stringResource(R.string.open_browser)) }
            },
            dismissButton = { TextButton(onClick = { webPage = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

@Composable
private fun CaptchaDialog(captcha: Followed.Captcha, onAnswer: (String) -> Unit, onDismiss: () -> Unit) {
    var text by remember(captcha) { mutableStateOf("") }
    val image by produceState<Bitmap?>(null, captcha) {
        value = withContext(Dispatchers.IO) { Native.catalogueTake(captcha.token)?.let { BitmapFactory.decodeByteArray(it, 0, it.size) } }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        // the whole width of the screen: the default dialog is too narrow to read the picture
        properties = DialogProperties(usePlatformDefaultWidth = false),
        modifier = Modifier.fillMaxWidth(0.96f),
        title = { Text(stringResource(R.string.captcha)) },
        text = {
            Column {
                image?.let {
                    Image(
                        it.asImageBitmap(),
                        contentDescription = null,
                        Modifier.fillMaxWidth().padding(vertical = 4.dp),
                        contentScale = ContentScale.FillWidth,
                        filterQuality = FilterQuality.High,
                    )
                }
                OutlinedTextField(
                    text,
                    onValueChange = { text = it },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { onAnswer(text.trim()) }),
                )
            }
        },
        confirmButton = { TextButton(onClick = { onAnswer(text.trim()) }) { Text("OK") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}
