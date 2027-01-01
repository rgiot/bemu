package org.bemu.droid

import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

/** The catalogues of the native side (see [Native.catalogueFields]) and how the app calls them. */
private val CATALOGUES = listOf(
    "demozoo" to "Demozoo",
    "pouet" to "Pouet",
    "power" to "CPC Power",
    "rulez" to "CPCRulez",
)

/** The Demozoo API key is asked for when the error starts with this. */
private const val NEEDS_KEY = "needs-key:"

private class FormField(val key: String, val label: String, val choice: Boolean, val choices: List<Pair<String, String>>)

private class SecretForm(val name: String, val what: String, val helpUrl: String)

private class Form(val fields: List<FormField>, val secret: SecretForm?)

private class Entry(val id: String, val title: String, val authors: String, val kind: String, val date: String)

private class ResultPage(val entries: List<Entry>, val number: Int, val more: Boolean, val total: Int?)

private class Link(val label: String, val url: String)

private class Sheet(
    val title: String,
    val authors: List<String>,
    val date: String,
    val kind: String,
    val platforms: List<String>,
    val description: String,
    val screenshot: String?,
    val links: List<Link>,
)

/** What following a link gave. */
private sealed class Followed {
    class File(val name: String, val token: Long) : Followed()
    class Captcha(val state: String, val token: Long) : Followed()
    class WebPage(val url: String) : Followed()
    class Failed(val error: String) : Followed()
}

private fun strings(array: JSONArray?): List<String> =
    if (array == null) emptyList() else (0 until array.length()).map { array.getString(it) }

private fun parseForm(json: String): Form? = try {
    val o = JSONObject(json)
    if (o.has("error")) null else Form(
        fields = o.getJSONArray("fields").let { a ->
            (0 until a.length()).map { i ->
                val f = a.getJSONObject(i)
                val choices = f.optJSONArray("choices")
                FormField(
                    f.getString("key"),
                    f.getString("label"),
                    f.getString("kind") == "choice",
                    if (choices == null) emptyList() else (0 until choices.length()).map {
                        choices.getJSONObject(it).let { c -> c.getString("value") to c.getString("label") }
                    },
                )
            }
        },
        secret = o.optJSONObject("secret")?.let {
            SecretForm(it.getString("name"), it.optString("what"), it.optString("help_url"))
        },
    )
} catch (e: Exception) {
    null
}

/** The page, or the error (a Pair's second). */
private fun parsePage(json: String): Pair<ResultPage?, String> = try {
    val o = JSONObject(json)
    if (o.has("error")) {
        null to o.getString("error")
    } else {
        val a = o.getJSONArray("entries")
        ResultPage(
            (0 until a.length()).map { i ->
                a.getJSONObject(i).let {
                    Entry(it.getString("id"), it.getString("title"), it.optString("authors"), it.optString("kind"), it.optString("date"))
                }
            },
            o.getInt("number"),
            o.getBoolean("more"),
            if (o.isNull("total")) null else o.getInt("total"),
        ) to ""
    }
} catch (e: Exception) {
    null to (e.message ?: "unreadable answer")
}

private fun parseSheet(json: String): Pair<Sheet?, String> = try {
    val o = JSONObject(json)
    if (o.has("error")) {
        null to o.getString("error")
    } else {
        val links = o.getJSONArray("links")
        Sheet(
            o.optString("title"),
            strings(o.optJSONArray("authors")),
            o.optString("date"),
            o.optString("kind"),
            strings(o.optJSONArray("platforms")),
            o.optString("description"),
            if (o.isNull("screenshot")) null else o.getString("screenshot"),
            (0 until links.length()).map { links.getJSONObject(it).let { l -> Link(l.optString("label"), l.getString("url")) } },
        ) to ""
    }
} catch (e: Exception) {
    null to (e.message ?: "unreadable answer")
}

private fun parseFollowed(json: String): Followed = try {
    val o = JSONObject(json)
    when {
        o.has("error") -> Followed.Failed(o.getString("error"))
        o.getString("type") == "file" -> Followed.File(o.getString("name"), o.getLong("token"))
        o.getString("type") == "captcha" -> Followed.Captcha(o.getString("state"), o.getLong("token"))
        o.getString("type") == "page" -> Followed.WebPage(o.getString("url"))
        else -> Followed.Failed("unknown answer")
    }
} catch (e: Exception) {
    Followed.Failed(e.message ?: "unreadable answer")
}

/** Opens a web page in the browser (http and https only). */
private fun openInBrowser(context: android.content.Context, url: String) {
    if (!url.startsWith("http://") && !url.startsWith("https://")) return
    try {
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    } catch (e: Exception) {
        Toast.makeText(context, "no browser: $url", Toast.LENGTH_LONG).show()
    }
}

/**
 * The online catalogues of Amstrad CPC / Amstrad Plus productions: Demozoo, Pouet, CPC Power and
 * CPCRulez, behind one screen. Everything is asked of the native side (rust/src/catalogues.rs), off
 * the main thread; an answer to a search that is not the last one asked is dropped.
 *
 * [onFile] gives a downloaded file to the emulator (off the main thread) and returns the answer of
 * [Native.load]. With [autorun] off, the button inserts the medium instead of running it.
 */
@Composable
fun CatalogueScreen(autorun: Boolean, onFile: (String, ByteArray) -> String, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var catalogue by remember { mutableStateOf(CATALOGUES[0].first) }
    var form by remember { mutableStateOf<Form?>(null) }
    var text by remember { mutableStateOf("") }
    var values by remember { mutableStateOf<Map<String, String>>(emptyMap()) }
    var result by remember { mutableStateOf<ResultPage?>(null) }
    var selected by remember { mutableStateOf<Entry?>(null) }
    var sheet by remember { mutableStateOf<Sheet?>(null) }
    var error by remember { mutableStateOf("") }
    var status by remember { mutableStateOf("") }
    var searching by remember { mutableStateOf(false) }
    var key by remember { mutableStateOf("") }
    var captcha by remember { mutableStateOf<Followed.Captcha?>(null) }
    var captchaImage by remember { mutableStateOf<Bitmap?>(null) }
    var captchaAnswer by remember { mutableStateOf("") }
    var webPage by remember { mutableStateOf<String?>(null) }
    var menu by remember { mutableStateOf(false) }
    // a search or a sheet is dropped when another was asked meanwhile
    var searchId by remember { mutableIntStateOf(0) }
    var sheetId by remember { mutableIntStateOf(0) }

    BackHandler(onBack = onClose)

    val action = if (autorun) "Run" else "Insert"

    fun query(): String = JSONObject()
        .put("text", text)
        .put("fields", JSONObject(values))
        .toString()

    fun search(page: Int) {
        val id = ++searchId
        val name = catalogue
        val asked = query()
        searching = true
        error = ""
        scope.launch {
            val json = withContext(Dispatchers.IO) { Native.catalogueSearch(name, asked, page) }
            if (id != searchId) return@launch
            searching = false
            val (parsed, message) = parsePage(json)
            if (parsed != null) result = parsed else error = message
        }
    }

    fun chooseCatalogue(name: String) {
        searchId++
        sheetId++
        catalogue = name
        form = null
        text = ""
        values = emptyMap()
        result = null
        selected = null
        sheet = null
        error = ""
        status = ""
    }

    // the form of the catalogue, then its first page
    LaunchedEffect(catalogue) {
        val name = catalogue
        val loaded = withContext(Dispatchers.IO) { parseForm(Native.catalogueFields(name)) }
        if (name != catalogue) return@LaunchedEffect
        form = loaded
        values = loaded?.fields?.filter { it.choice }?.associate { it.key to (it.choices.firstOrNull()?.first ?: "") } ?: emptyMap()
        search(0)
    }

    fun show(entry: Entry) {
        val id = ++sheetId
        val name = catalogue
        selected = entry
        sheet = null
        status = "loading…"
        scope.launch {
            val json = withContext(Dispatchers.IO) { Native.catalogueSheet(name, entry.id) }
            if (id != sheetId) return@launch
            val (parsed, message) = parseSheet(json)
            status = ""
            if (parsed != null) sheet = parsed else error = message
        }
    }

    /** What a link gave: the file goes in the emulator, a captcha is asked, a page is offered. */
    fun handle(followed: Followed) {
        when (followed) {
            is Followed.File -> {
                status = "opening ${followed.name}…"
                scope.launch {
                    val answer = withContext(Dispatchers.IO) {
                        val bytes = Native.catalogueTake(followed.token)
                        if (bytes == null) "error:the file is gone" else onFile(followed.name, bytes)
                    }
                    status = ""
                    if (answer.startsWith("error:")) {
                        error = answer.removePrefix("error:")
                    } else {
                        val typed = answer.removePrefix("ok:")
                        Toast.makeText(
                            context,
                            if (typed.isEmpty()) followed.name else "${followed.name}: ${MainActivity.plain(typed)}",
                            Toast.LENGTH_SHORT,
                        ).show()
                        onClose()
                    }
                }
            }
            is Followed.Captcha -> {
                status = ""
                scope.launch {
                    val bytes = withContext(Dispatchers.IO) { Native.catalogueTake(followed.token) }
                    captchaImage = bytes?.let { BitmapFactory.decodeByteArray(it, 0, it.size) }
                    captchaAnswer = ""
                    captcha = followed
                }
            }
            is Followed.WebPage -> {
                status = ""
                webPage = followed.url
            }
            is Followed.Failed -> {
                status = ""
                error = followed.error
            }
        }
    }

    fun follow(link: Link) {
        val name = catalogue
        status = "downloading ${link.label}…"
        error = ""
        scope.launch {
            val json = withContext(Dispatchers.IO) { Native.catalogueResolve(name, link.label, link.url) }
            handle(parseFollowed(json))
        }
    }

    fun answerCaptcha(state: String, answer: String) {
        val name = catalogue
        captcha = null
        status = "checking the answer…"
        scope.launch {
            val json = withContext(Dispatchers.IO) { Native.catalogueAnswer(name, state, answer) }
            handle(parseFollowed(json))
        }
    }

    fun saveKey(secret: SecretForm) {
        val value = key
        key = ""
        scope.launch {
            val failed = withContext(Dispatchers.IO) { Native.catalogueSetSecret(secret.name, value) }
            if (failed != null) error = failed else search(0)
        }
    }

    val white = Color(0xFFFFFFFF)
    val grey = Color(0xFFCCCCCC)
    val dim = Color(0xFF888888)

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(Color(0xFF15151C))
            .padding(8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(
                text = "Catalogues — Amstrad CPC / Amstrad Plus",
                style = MaterialTheme.typography.titleMedium,
                color = white,
                modifier = Modifier.weight(1f),
            )
            ToolButton2("Close") { onClose() }
        }
        Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Box {
                ToolButton2("${CATALOGUES.first { it.first == catalogue }.second} ▾") { menu = true }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    for ((name, label) in CATALOGUES) {
                        DropdownMenuItem(text = { Text(label) }, onClick = { menu = false; if (name != catalogue) chooseCatalogue(name) })
                    }
                }
            }
            TextField(
                value = text,
                onValueChange = { text = it },
                label = { Text("Search", color = grey) },
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = androidx.compose.ui.text.input.ImeAction.Search),
                keyboardActions = androidx.compose.foundation.text.KeyboardActions(onSearch = { search(0) }),
                modifier = Modifier.weight(1f),
            )
            ToolButton2("Search") { search(0) }
        }
        form?.fields?.takeIf { it.isNotEmpty() }?.let { fields ->
            FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                for (field in fields) {
                    if (field.choice) {
                        var open by remember { mutableStateOf(false) }
                        val current = values[field.key].orEmpty()
                        Box {
                            ToolButton2("${field.label}: ${field.choices.firstOrNull { it.first == current }?.second ?: current} ▾") { open = true }
                            DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
                                for ((value, label) in field.choices) {
                                    DropdownMenuItem(
                                        text = { Text(label) },
                                        onClick = { open = false; values = values + (field.key to value); search(0) },
                                    )
                                }
                            }
                        }
                    } else {
                        TextField(
                            value = values[field.key].orEmpty(),
                            onValueChange = { values = values + (field.key to it) },
                            label = { Text(field.label, color = grey) },
                            singleLine = true,
                        )
                    }
                }
            }
        }
        val needsKey = error.startsWith(NEEDS_KEY)
        val secret = form?.secret
        if (needsKey && secret != null) {
            Text(text = error.removePrefix(NEEDS_KEY).trim(), color = grey)
            Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                TextField(
                    value = key,
                    onValueChange = { key = it },
                    label = { Text(secret.what.ifEmpty { "API key" }, color = grey) },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    modifier = Modifier.weight(1f),
                )
                ToolButton2("Save") { saveKey(secret) }
                if (secret.helpUrl.isNotEmpty()) ToolButton2("Get a key") { openInBrowser(context, secret.helpUrl) }
            }
        } else if (error.isNotEmpty()) {
            Text(text = error, color = Color.Red)
        }
        if (status.isNotEmpty() || searching) {
            Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                CircularProgressIndicator(modifier = Modifier.padding(end = 8.dp))
                Text(text = status.ifEmpty { "Searching…" }, style = MaterialTheme.typography.bodySmall, color = grey)
            }
        }
        Row(modifier = Modifier.weight(1f).fillMaxWidth()) {
            // left: the page of productions, and the previous/next buttons
            Column(modifier = Modifier.weight(1f)) {
                LazyColumn(modifier = Modifier.weight(1f), contentPadding = androidx.compose.foundation.layout.PaddingValues(top = 4.dp)) {
                    items(result?.entries.orEmpty()) { entry ->
                        Column(modifier = Modifier.fillMaxWidth().clickable { show(entry) }.padding(vertical = 3.dp)) {
                            Text(text = entry.title, style = MaterialTheme.typography.bodyMedium, color = white)
                            Text(
                                text = listOf(entry.authors, entry.kind, entry.date).filter { it.isNotEmpty() }.joinToString(" · "),
                                style = MaterialTheme.typography.bodySmall,
                                color = dim,
                            )
                        }
                    }
                }
                result?.let { page ->
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        ToolButton2("Previous") { if (page.number > 0) search(page.number - 1) }
                        Text(
                            text = "Page ${page.number + 1}" + (page.total?.let { " · $it" } ?: ""),
                            style = MaterialTheme.typography.bodySmall,
                            color = grey,
                            modifier = Modifier.weight(1f),
                        )
                        ToolButton2("Next") { if (page.more) search(page.number + 1) }
                    }
                }
            }
            // right: the sheet of the production selected
            Column(modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(start = 8.dp)) {
                val shown = sheet
                if (selected == null) {
                    Text(text = "Select a production.", color = grey)
                } else if (shown != null) {
                    Text(text = shown.title, style = MaterialTheme.typography.titleLarge, color = white)
                    val line = listOf(shown.kind, shown.platforms.joinToString(", "), shown.date).filter { it.isNotEmpty() }.joinToString(" · ")
                    if (line.isNotEmpty()) Text(text = line, style = MaterialTheme.typography.bodyMedium, color = dim)
                    if (shown.authors.isNotEmpty()) {
                        Text(text = "by ${shown.authors.joinToString(" · ")}", style = MaterialTheme.typography.bodyMedium, color = grey)
                    }
                    shown.screenshot?.let { CatalogueImage(catalogue, it) }
                    if (shown.description.isNotEmpty()) {
                        Text(text = shown.description, style = MaterialTheme.typography.bodySmall, color = grey, modifier = Modifier.padding(vertical = 4.dp))
                    }
                    if (shown.links.isEmpty()) {
                        Text(text = "no downloadable file", style = MaterialTheme.typography.bodySmall, color = dim)
                    } else {
                        Text(text = "Downloads", style = MaterialTheme.typography.bodySmall, color = grey)
                        shown.links.forEach { link ->
                            Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                Text(
                                    text = link.label.ifEmpty { link.url.substringAfterLast('/') },
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = white,
                                    modifier = Modifier.weight(1f),
                                )
                                ToolButton2(action) { follow(link) }
                            }
                        }
                    }
                }
            }
        }
    }

    captcha?.let { pending ->
        AlertDialog(
            onDismissRequest = { captcha = null },
            // the whole width of the screen: the default dialog is too narrow to read the picture
            properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false),
            modifier = Modifier.fillMaxWidth(0.96f),
            title = { Text("Type what the picture says") },
            text = {
                Column {
                    captchaImage?.let {
                        Image(
                            bitmap = it.asImageBitmap(),
                            contentDescription = "Captcha",
                            contentScale = androidx.compose.ui.layout.ContentScale.FillWidth,
                            filterQuality = androidx.compose.ui.graphics.FilterQuality.High,
                            modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                        )
                    }
                    TextField(value = captchaAnswer, onValueChange = { captchaAnswer = it }, singleLine = true)
                }
            },
            confirmButton = { TextButton(onClick = { answerCaptcha(pending.state, captchaAnswer.trim()) }) { Text("OK") } },
            dismissButton = { TextButton(onClick = { captcha = null }) { Text("Cancel") } },
        )
    }

    webPage?.let { url ->
        AlertDialog(
            onDismissRequest = { webPage = null },
            title = { Text("This is a web page") },
            text = { Text("The site gives a web page, not a file you can $action here:\n$url") },
            confirmButton = { TextButton(onClick = { webPage = null; openInBrowser(context, url) }) { Text("Open in the browser") } },
            dismissButton = { TextButton(onClick = { webPage = null }) { Text("Cancel") } },
        )
    }
}

/** A remote picture (the sheet's screenshot): fetched off the main thread, then decoded. */
@Composable
private fun CatalogueImage(catalogue: String, url: String) {
    var bitmap by remember(url) { mutableStateOf<Bitmap?>(null) }
    var failed by remember(url) { mutableStateOf(false) }
    LaunchedEffect(catalogue, url) {
        val decoded = withContext(Dispatchers.IO) {
            Native.catalogueImage(catalogue, url)?.let { BitmapFactory.decodeByteArray(it, 0, it.size) }
        }
        bitmap = decoded
        failed = decoded == null
    }
    val shown = bitmap
    if (shown != null) {
        Image(
            bitmap = shown.asImageBitmap(),
            contentDescription = "Screenshot",
            modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
        )
    } else if (!failed) {
        Text(text = "loading screenshot…", color = Color(0xFF888888))
    }
}
