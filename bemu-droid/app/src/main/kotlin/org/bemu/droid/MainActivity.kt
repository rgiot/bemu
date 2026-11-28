package org.bemu.droid

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.pm.ActivityInfo
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Log
import android.view.InputDevice
import android.view.KeyEvent
import android.view.WindowManager
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.foundation.Image
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.IntentCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.delay
import kotlin.concurrent.thread
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/** Small styled text button reused by the Demozoo screen and the Open dialog. */
@Composable
fun ToolButton2(label: String, onClick: () -> Unit) {
    TextButton(onClick = onClick) {
        Text(label)
    }
}

data class DemozooAuthor(val name: String, val kind: String)
data class DemozooProd(
    val id: Long,
    val title: String,
    val type: String,
    val platforms: List<String>,
    val authors: List<DemozooAuthor>,
    val date: String?,
    val thumbnail: String?,
    val url: String,
)
data class DemozooScreenshot(val standardUrl: String?, val originalUrl: String?)
data class DemozooDownload(val name: String, val url: String)
data class DemozooDetail(
    val production: DemozooProd,
    val screenshot: DemozooScreenshot?,
    val downloads: List<DemozooDownload>,
)

/**
 * The Demozoo.org catalogue of Amstrad CPC / Amstrad Plus productions.
 *
 * The native side fetches the catalogue once and keeps it in a local cache; this screen only asks
 * for what it shows (the list, then a production's details and, on Play, its file).
 */
@Composable
private fun DemozooScreen(handle: Long, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    var prods by remember { mutableStateOf<List<DemozooProd>>(emptyList()) }
    var kinds by remember { mutableStateOf<List<String>>(emptyList()) }
    var search by remember { mutableStateOf("") }
    var kind by remember { mutableStateOf("") }
    var selected by remember { mutableStateOf<DemozooProd?>(null) }
    var detail by remember { mutableStateOf<DemozooDetail?>(null) }
    var status by remember { mutableStateOf("") }
    var error by remember { mutableStateOf("") }
    var loading by remember { mutableStateOf(true) }

    fun readAuthors(arr: JSONArray?): List<DemozooAuthor> {
        if (arr == null) return emptyList()
        return (0 until arr.length()).mapNotNull { i ->
            val o = arr.getJSONObject(i)
            DemozooAuthor(o.getString("name"), o.getString("kind"))
        }
    }

    fun readStrings(arr: JSONArray?): List<String> {
        if (arr == null) return emptyList()
        return (0 until arr.length()).map { arr.getString(it) }
    }

    fun readProd(o: JSONObject): DemozooProd? {
        return try {
            DemozooProd(
                id = o.getLong("id"),
                title = o.getString("title"),
                type = o.getString("type"),
                platforms = readStrings(o.optJSONArray("platforms")),
                authors = readAuthors(o.optJSONArray("authors")),
                date = o.optString("date", null).takeIf { it.isNotEmpty() },
                thumbnail = o.optString("thumbnail", null).takeIf { it.isNotEmpty() },
                url = o.getString("url"),
            )
        } catch (e: Exception) {
            null
        }
    }

    suspend fun loadCatalogue(): List<DemozooProd> {
        val json = Native.demozooCatalog()
        return try {
            val arr = JSONArray(json)
            (0 until arr.length()).mapNotNull { i -> readProd(arr.getJSONObject(i)) }
        } catch (e: Exception) {
            error = e.message ?: "catalogue unavailable"
            emptyList()
        }
    }

    suspend fun loadDetail(id: Long): DemozooDetail? {
        val json = Native.demozooDetails(id)
        return try {
            val obj = JSONObject(json)
            if (obj.has("error")) {
                error = obj.getString("error")
                null
            } else {
                val prodObj = obj.getJSONObject("production")
                val prod = readProd(prodObj)!!
                val screenshot = if (obj.has("screenshot") && !obj.isNull("screenshot")) {
                    val s = obj.getJSONObject("screenshot")
                    DemozooScreenshot(
                        standardUrl = s.optString("standard_url", null).takeIf { it.isNotEmpty() },
                        originalUrl = s.optString("original_url", null).takeIf { it.isNotEmpty() },
                    )
                } else null
                val downloads = if (obj.has("downloads") && !obj.isNull("downloads")) {
                    val arr = obj.getJSONArray("downloads")
                    (0 until arr.length()).map { i ->
                        val o = arr.getJSONObject(i)
                        DemozooDownload(o.getString("name"), o.getString("url"))
                    }
                } else emptyList()
                DemozooDetail(prod, screenshot, downloads)
            }
        } catch (e: Exception) {
            error = e.message ?: "details unavailable"
            null
        }
    }

    var expanded by remember { mutableStateOf(false) }
    val context = LocalContext.current
    DropdownMenu(
        expanded = expanded,
        onDismissRequest = { expanded = false },
    ) {
        DropdownMenuItem(text = { Text("All") }, onClick = { kind = ""; expanded = false })
        for (k in kinds) {
            DropdownMenuItem(text = { Text(k) }, onClick = { kind = k; expanded = false })
        }
    }

    LaunchedEffect(Unit) {
        scope.launch {
            val list = withContext(Dispatchers.Default) { loadCatalogue() }
            prods = list
            kinds = list.map { it.type }.distinct().sorted()
            loading = false
        }
    }

    val filtered = prods.filter { p ->
        val q = search.lowercase()
        p.title.lowercase().contains(q) &&
            (kind.isEmpty() || p.type.equals(kind, ignoreCase = true))
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(8.dp)
            .background(Color(0xFF15151C)),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(
                text = "Demozoo — Amstrad CPC / Amstrad Plus",
                style = MaterialTheme.typography.titleMedium,
                color = Color(0xFFFFFFFF),
                modifier = Modifier.weight(1f),
            )
            ToolButton2("Close") { onClose() }
        }
        Row(modifier = Modifier.fillMaxWidth()) {
            androidx.compose.material3.TextField(
                value = search,
                onValueChange = { search = it },
                label = { Text("Search by name", color = Color(0xFFCCCCCC)) },
                singleLine = true,
                modifier = Modifier.weight(1f),
            )
            ToolButton2("Kind: $kind") { expanded = true }
            ToolButton2("Clear") { search = ""; kind = "" }
        }
        if (error.isNotEmpty()) {
            Text(text = error, color = androidx.compose.ui.graphics.Color.Red)
        }
        if (status.isNotEmpty()) {
            Text(text = status, style = MaterialTheme.typography.bodySmall, color = Color(0xFFCCCCCC))
        }
        if (loading) {
            Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                CircularProgressIndicator(modifier = Modifier.padding(end = 8.dp))
                Text(text = "Loading catalogue…", color = Color(0xFFCCCCCC))
            }
        }
        Row(modifier = Modifier.weight(1f).fillMaxWidth()) {
            // left column: the production list
            LazyColumn(
                modifier = Modifier.weight(1f),
                contentPadding = androidx.compose.foundation.layout.PaddingValues(top = 4.dp),
            ) {
                items(filtered) { p ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable { selected = p; detail = null; scope.launch { loadDetail(p.id) } },
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(text = p.title, style = MaterialTheme.typography.bodyMedium, color = Color(0xFFFFFFFF))
                            Text(
                                text = listOf(p.type, p.date.orEmpty()).filter { it.isNotEmpty() }.joinToString(" · "),
                                style = MaterialTheme.typography.bodySmall,
                                color = androidx.compose.ui.graphics.Color(0xFF888888),
                            )
                        }
                    }
                }
            }
            // right column: the summary sheet
            Column(
                modifier = Modifier
                    .weight(1f)
                    
                    .verticalScroll(rememberScrollState())
                    .padding(start = 8.dp),
            ) {
                if (selected == null) {
                    Text(text = "Select a production.", color = Color(0xFFCCCCCC))
                } else {
                    val p = selected!!
                    Text(text = p.title, style = MaterialTheme.typography.titleLarge, color = Color(0xFFFFFFFF))
                    Text(
                        text = listOf(p.type, p.platforms.joinToString(", "), p.date.orEmpty())
                            .filter { it.isNotEmpty() }
                            .joinToString(" · "),
                        style = MaterialTheme.typography.bodyMedium,
                        color = androidx.compose.ui.graphics.Color(0xFF888888),
                    )
                    if (p.authors.isNotEmpty()) {
                        Text(
                            text = "by ${p.authors.map { it.name }.joinToString(" · ")}",
                            style = MaterialTheme.typography.bodyMedium,
                            color = Color(0xFFCCCCCC),
                        )
                    }
                    if (detail == null && p.url.isNotEmpty()) {
                        ToolButton2("Details") { scope.launch { loadDetail(p.id) } }
                    }
                    detail?.let { d ->
                        d.screenshot?.standardUrl?.let { url ->
                            Text(text = "Screenshot", style = MaterialTheme.typography.bodySmall, color = Color(0xFFCCCCCC))
                            DemozooScreenshotImage(url)
                        }
                        if (d.downloads.isNotEmpty()) {
                            Text(text = "Downloads", style = MaterialTheme.typography.bodySmall, color = Color(0xFFCCCCCC))
                            d.downloads.forEach { dl ->
                                Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                    Text(
                                        text = dl.name,
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = Color(0xFFFFFFFF),
                                        modifier = Modifier.weight(1f),
                                    )
                                    ToolButton2("Play") {
                                        scope.launch {
                                            status = "downloading ${dl.name}…"
                                            val bytes = withContext(Dispatchers.Default) {
                                                Native.demozooFetchBytes(dl.url)
                                            }
                                            val name = dl.name.ifEmpty {
                                                dl.url.substringAfterLast('/').ifEmpty { "demo" }
                                            }
                                            val answer = Native.load(handle, name, bytes)
                                            status = if (answer.startsWith("ok:")) "inserted: ${answer.removePrefix("ok:")}" else "error: $answer"
                                        }
                                    }
                                }
                            }
                        }
                        if (d.downloads.isEmpty()) {
                            Text(text = "no downloadable file", style = MaterialTheme.typography.bodySmall, color = Color(0xFF888888))
                        }
                    }
                    ToolButton2("Close") { selected = null; detail = null }
                }
            }
        }
    }
}

/**
 * Shows a remote screenshot: fetches the bytes and decodes them into an Image.
 */
@Composable
private fun DemozooScreenshotImage(url: String) {
    val scope = rememberCoroutineScope()
    var bitmap by remember(url) { mutableStateOf<android.graphics.Bitmap?>(null) }
    LaunchedEffect(url) {
        scope.launch {
            val bytes = withContext(Dispatchers.Default) { Native.demozooFetchBytes(url) }
            bitmap = android.graphics.BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
        }
    }
    val bmp = bitmap
    if (bmp != null) {
        androidx.compose.foundation.Image(
            bitmap = bmp.asImageBitmap(),
            contentDescription = "Screenshot",
            modifier = Modifier
                .fillMaxWidth()
                .padding(vertical = 4.dp),
        )
    } else {
        Text(text = "loading screenshot…", color = Color(0xFF888888))
    }
}/**
 * The app's one activity: the emulator (in Rust, see [Native]) on the screen, the media given to it
 * from the file picker or from other apps ("Open with", "Share"), started by themselves.
 */
class MainActivity : ComponentActivity(), Controls {
    override var handle = 0L
        private set
    private var settings by mutableStateOf(Settings())
    private var showSettings by mutableStateOf(false)
    private var showLicences by mutableStateOf(false)
    private var showDiagnostics by mutableStateOf(false)
    private var showDemozoo by mutableStateOf(false)
    /** The phone was found too slow for the CTM: the app says so (once). */
    private var crtDropped by mutableStateOf(false)
    /** Whether a cartridge (CPR) is inserted: BemuScreen shows the joystick then. */
    override var cartridgeLoaded: Boolean
        get() = _cartridgeLoaded
        set(value) {
            _cartridgeLoaded = value
        }
    private var _cartridgeLoaded = false
    /** Whether the Open dialog (recent files + browser) is shown. */
    private var showOpenDialog by mutableStateOf(false)
    /**
     * The screen's orientation, remembered: "landscape", "portrait" or "auto" (follows the device).
     * A locked screen otherwise resets it to portrait on the next unlock, even though the phone has
     * not turned: the activity is held in that orientation so the picture, the joystick and the
     * keyboard keep their place.
     */
    private var orientation = "landscape"

    private val picker = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri?.let { fileUri ->
            addRecentFile(fileUri)
            load(fileUri)
        }
    }

    /** The M4's SD card: a folder of the app's on the shared storage, what RulezCharge downloads. */
    private val sdFolder: File
        get() = File(getExternalFilesDir(null) ?: filesDir, "m4sd").apply { mkdirs() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        fullScreen()
        settings = Settings.load(this)
        // the orientation, remembered: a locked screen otherwise resets it to portrait on the next
        // unlock, even though the phone has not turned
        orientation = settings.orientation
        applyOrientation()
        Licences.preload(this)
        val stateFolder = File(filesDir, "state")
        // a machine saved comes back only when Android ended the app and brings the screen back;
        // a launch by the user (or after an update) starts a new one
        if (savedInstanceState == null) stateFolder.deleteRecursively()
        handle = Native.create(this, settings.toEngineJson(), sdFolder.absolutePath, stateFolder.absolutePath)
        if (handle == 0L) {
            Toast.makeText(this, "The emulator could not start", Toast.LENGTH_LONG).show()
        }
        setContent {
            val language = settings.language()
            val legends = remember(language) { parseKeyLegends(Native.keyLegends(language)) }
            MaterialTheme(colorScheme = darkColorScheme()) {
                CompositionLocalProvider(LocalVibrate provides settings.vibrate, LocalKeyLegends provides legends) {
                    BemuScreen(this)
                }
                if (showOpenDialog) {
                    OpenDialog()
                }
                if (showSettings) {
                    SettingsDialog(
                        initial = settings,
                        onApply = { applySettings(it) },
                        onLicences = {
                            showSettings = false
                            showLicences = true
                        },
                        onDiagnostics = {
                            showDiagnostics = true
                        },
                        onDismiss = { showSettings = false },
                    )
                }
                if (showLicences) {
                    LicencesScreen(onClose = { showLicences = false })
                }
                if (showDiagnostics) {
                    var report by remember { mutableStateOf("Collecting measurements...") }
                    LaunchedEffect(handle) {
                        while (true) {
                            report = Native.diagnostics(handle)
                            delay(1000)
                        }
                    }
                    AlertDialog(
                        onDismissRequest = { showDiagnostics = false },
                        title = { Text("Performance diagnostics") },
                        text = { Text(report, Modifier.verticalScroll(rememberScrollState())) },
                        confirmButton = {
                            TextButton(onClick = {
                                val clipboard = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                                clipboard.setPrimaryClip(ClipData.newPlainText("bemu diagnostics", report))
                                Toast.makeText(this, "Diagnostics copied", Toast.LENGTH_SHORT).show()
                            }) { Text("Copy") }
                        },
                        dismissButton = {
                            TextButton(onClick = { showDiagnostics = false }) { Text("Close") }
                        },
                    )
                }
                // the emulator tells when the phone is too slow for the CTM
                LaunchedEffect(Unit) {
                    while (true) {
                        delay(1000)
                        if (Native.takeCrtDropped(handle)) crtDropped = true
                    }
                }
                if (crtDropped) {
                    AlertDialog(
                        onDismissRequest = { slowPhone(keepCrt = false) },
                        title = { Text("CTM monitor turned off") },
                        text = {
                            Text(
                                "This phone is too slow to draw the CTM644's picture at the CPC's speed: " +
                                    "the picture is now shown raw. You can turn the CTM on again in Settings.",
                            )
                        },
                        confirmButton = { TextButton(onClick = { slowPhone(keepCrt = false) }) { Text("OK") } },
                        dismissButton = { TextButton(onClick = { slowPhone(keepCrt = true) }) { Text("Keep the CTM") } },
                    )
                }
                if (showDemozoo) {
                    DemozooScreen(handle) { showDemozoo = false }
                }
            }
        }
        if (savedInstanceState == null) {
            handleIntent(intent)
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleIntent(intent)
    }

    override fun onResume() {
        super.onResume()
        fullScreen()
        // the phone must not sleep while the emulator is shown: a locked screen is where the
        // picture, the orientation and the machine are otherwise lost
        window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        applyOrientation()
        Native.pause(handle, false)
    }

    override fun onStop() {
        // in the background Android may end the app: the machine comes back as it was
        Native.save(handle)?.let { Log.w("bemu", "not saved: $it") }
        super.onStop()
    }

    override fun onPause() {
        window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        Native.pause(handle, true)
        super.onPause()
    }

    override fun onDestroy() {
        if (handle != 0L) {
            Native.destroy(handle)
            handle = 0L
        }
        super.onDestroy()
    }

    private fun fullScreen() {
        WindowCompat.getInsetsController(window, window.decorView).apply {
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
    }

    private fun handleIntent(intent: Intent?) {
        val uri = when (intent?.action) {
            Intent.ACTION_VIEW -> intent.data
            Intent.ACTION_SEND -> IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
            else -> null
        }
        uri?.let(::load)
    }

    /** The file at [uri] read and given to the emulator, off the UI thread. */
    private fun load(uri: Uri) {
        val isCartridge = uri.lastPathSegment?.lowercase()?.endsWith(".cpr") == true
        if (isCartridge) cartridgeLoaded = true
        runOnUiThread { addRecentFile(uri) }
        thread(name = "bemu-load") {
            val name = displayName(uri)
            val answer = try {
                val bytes = contentResolver.openInputStream(uri)?.use(::readAtMost)
                if (bytes == null) "error:$name: unreadable or too big" else Native.load(handle, name, bytes)
            } catch (e: Exception) {
                "error:$name: ${e.message}"
            }
            // the CI's smoke test reads it (bemu-droid/tests/smoke.sh)
            Log.i("bemu", "load $name: $answer")
            runOnUiThread {
                val message = when {
                    answer.startsWith("error:") -> answer.removePrefix("error:")
                    answer == "ok:" -> name
                    else -> "$name: ${plain(answer.removePrefix("ok:"))}"
                }
                Toast.makeText(this, message, Toast.LENGTH_SHORT).show()
            }
        }
    }

    /** The stream's bytes, none beyond [MAX_FILE]. */
    private fun readAtMost(input: java.io.InputStream): ByteArray? {
        val out = java.io.ByteArrayOutputStream()
        val buffer = ByteArray(64 * 1024)
        while (true) {
            val read = input.read(buffer)
            if (read < 0) return out.toByteArray()
            out.write(buffer, 0, read)
            if (out.size() > MAX_FILE) return null
        }
    }

    private fun displayName(uri: Uri): String {
        if (uri.scheme == "content") {
            contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
                if (cursor.moveToFirst()) {
                    cursor.getString(0)?.let { return it }
                }
            }
        }
        return uri.lastPathSegment?.substringAfterLast('/') ?: "file"
    }

    /** The compatible extensions the Open dialog offers. */
    private fun isCompatible(name: String): Boolean {
        val l = name.lowercase()
        return l.endsWith(".dsk") || l.endsWith(".zip") || l.endsWith(".sna") || l.endsWith(".cpr") ||
            l.endsWith(".cdt") || l.endsWith(".tzx") || l.endsWith(".hfe")
    }

    /** The last files the user opened, most recent first, from the preferences. */
    private fun loadRecentFiles(): List<Uri> {
        val json = getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).getString(RECENT_KEY, null) ?: return emptyList()
        return try {
            val arr = org.json.JSONArray(json)
            (0 until arr.length()).mapNotNull { i -> arr.optString(i, null)?.let { Uri.parse(it) } }
        } catch (e: Exception) {
            emptyList()
        }
    }

    /** Remembers [uri] as recently opened (most recent first, capped). */
    private fun addRecentFile(uri: Uri) {
        val existing = loadRecentFiles().filter { it != uri }
        val updated = (listOf(uri) + existing).take(MAX_RECENT)
        try {
            val arr = org.json.JSONArray()
            updated.forEach { arr.put(it.toString()) }
            getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).edit()
                .putString(RECENT_KEY, arr.toString())
                .apply()
        } catch (e: Exception) {}
    }

    /** The answer to the slow phone's notice: the raw picture saved in the settings, or the CTM kept. */
    private fun slowPhone(keepCrt: Boolean) {
        crtDropped = false
        if (keepCrt) {
            Native.keepCrt(handle)
        } else {
            settings = settings.copy(ctm = false)
            settings.save(this)
        }
    }

    private fun applySettings(new: Settings) {
        showSettings = false
        val error = Native.configure(handle, new.toEngineJson())
        if (error != null) {
            Toast.makeText(this, error, Toast.LENGTH_LONG).show()
        } else {
            settings = new
            new.save(this)
        }
    }

    // Controls

    override fun open() {
        showOpenDialog = true
    }

    /** Shows the Open dialog: recent files first, then a browser for compatible files. */
    @Composable
    private fun OpenDialog() {
        val recentFiles by remember { mutableStateOf(loadRecentFiles()) }
        val recent = recentFiles.take(MAX_RECENT)
        AlertDialog(
            onDismissRequest = { showOpenDialog = false },
            title = { Text("Open") },
            confirmButton = {},
            text = {
                Column(modifier = Modifier.fillMaxWidth()) {
                    if (recent.isNotEmpty()) {
                        Text("Recent", fontSize = 14.sp, modifier = Modifier.padding(top = 4.dp, bottom = 4.dp))
                        FlowRow {
                            recent.forEach { uri ->
                                val name = uri.lastPathSegment ?: uri.toString()
                                ToolButton2(name) {
                                    showOpenDialog = false
                                    load(uri)
                                }
                            }
                        }
                        Text("Browse", fontSize = 14.sp, modifier = Modifier.padding(top = 8.dp, bottom = 4.dp))
                    }
                    ToolButton2("Browse files…") {
                        showOpenDialog = false
                        picker.launch(arrayOf("*/*"))
                    }
                }
            },
            dismissButton = {
                TextButton(onClick = { showOpenDialog = false }) { Text("Cancel") }
            },
        )
    }

    override fun reset() {
        Native.reset(handle)
    }

    override fun rotate() {
        orientation = when (orientation) {
            "landscape" -> "portrait"
            "portrait" -> "auto"
            else -> "landscape"
        }
        settings = settings.copy(orientation = orientation)
        settings.save(this)
        applyOrientation()
    }

    /** Holds the screen in its remembered orientation, re-asserted on each resume and by [rotate]. */
    private fun applyOrientation() {
        requestedOrientation = when (orientation) {
            "landscape" -> ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
            "portrait" -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
            else -> ActivityInfo.SCREEN_ORIENTATION_USER
        }
    }

    override fun settings() {
        showSettings = true
    }

    override fun demozoo() {
        showDemozoo = true
    }

    // a hardware keyboard and a gamepad

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean =
        physicalKey(keyCode, event, true) || super.onKeyDown(keyCode, event)

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean =
        physicalKey(keyCode, event, false) || super.onKeyUp(keyCode, event)

    private var padBits = 0

    private fun physicalKey(keyCode: Int, event: KeyEvent, down: Boolean): Boolean {
        if (event.repeatCount > 0) return true
        val gamepad = event.source and (InputDevice.SOURCE_GAMEPAD or InputDevice.SOURCE_JOYSTICK) != 0
        if (gamepad) {
            val bit = when (keyCode) {
                KeyEvent.KEYCODE_DPAD_UP -> Joystick.UP
                KeyEvent.KEYCODE_DPAD_DOWN -> Joystick.DOWN
                KeyEvent.KEYCODE_DPAD_LEFT -> Joystick.LEFT
                KeyEvent.KEYCODE_DPAD_RIGHT -> Joystick.RIGHT
                KeyEvent.KEYCODE_BUTTON_A -> Joystick.FIRE1
                KeyEvent.KEYCODE_BUTTON_B -> Joystick.FIRE2
                else -> 0
            }
            if (bit != 0) {
                padBits = if (down) padBits or bit else padBits and bit.inv()
                Native.joystick(handle, padBits)
                return true
            }
        }
        val number = KEYS[keyCode] ?: return false
        Native.key(handle, number, down)
        return true
    }

    companion object {
        /** Media bigger than this are refused (a DSK is a few hundred K). */
        private const val MAX_FILE = 32 * 1024 * 1024
        /** The shared preferences key for the recent-files history. */
        private const val PREFERENCES = "bemu"
        /** The shared preferences key for the recent-files history. */
        private const val RECENT_KEY = "recent_files"
        /** The Open dialog shows at most this many recent files. */
        private const val MAX_RECENT = 8

        /** The autorun's text in plain words: RUN"DISC rather than RUN"DISC\(RET). */
        fun plain(typed: String) = typed.replace(Regex("""\\\((RET|WAIT [^)]*)\)"""), " ").trim()

        /** A hardware keyboard's keys, to the CPC's (the firmware's numbers). */
        private val KEYS: Map<Int, Int> = buildMap {
            val letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
            val letterNumbers = intArrayOf(
                69, 54, 62, 61, 58, 53, 52, 44, 35, 45, 37, 36, 38, 46, 34, 27, 67, 50, 60, 51, 42, 55, 59, 63, 43, 71,
            )
            letters.forEachIndexed { i, _ -> put(KeyEvent.KEYCODE_A + i, letterNumbers[i]) }
            val digitNumbers = intArrayOf(32, 64, 65, 57, 56, 49, 48, 41, 40, 33)
            for (d in 0..9) put(KeyEvent.KEYCODE_0 + d, digitNumbers[d])
            put(KeyEvent.KEYCODE_SPACE, 47)
            put(KeyEvent.KEYCODE_ENTER, 18)
            put(KeyEvent.KEYCODE_NUMPAD_ENTER, 6)
            put(KeyEvent.KEYCODE_DEL, 79)
            put(KeyEvent.KEYCODE_FORWARD_DEL, 16)
            put(KeyEvent.KEYCODE_ESCAPE, 66)
            put(KeyEvent.KEYCODE_TAB, 68)
            put(KeyEvent.KEYCODE_SHIFT_LEFT, 21)
            put(KeyEvent.KEYCODE_SHIFT_RIGHT, 21)
            put(KeyEvent.KEYCODE_CTRL_LEFT, 23)
            put(KeyEvent.KEYCODE_CTRL_RIGHT, 23)
            put(KeyEvent.KEYCODE_ALT_LEFT, 9)
            put(KeyEvent.KEYCODE_CAPS_LOCK, 70)
            put(KeyEvent.KEYCODE_DPAD_UP, 0)
            put(KeyEvent.KEYCODE_DPAD_RIGHT, 1)
            put(KeyEvent.KEYCODE_DPAD_DOWN, 2)
            put(KeyEvent.KEYCODE_DPAD_LEFT, 8)
            put(KeyEvent.KEYCODE_MINUS, 25)
            put(KeyEvent.KEYCODE_EQUALS, 24)
            put(KeyEvent.KEYCODE_LEFT_BRACKET, 26)
            put(KeyEvent.KEYCODE_RIGHT_BRACKET, 17)
            put(KeyEvent.KEYCODE_BACKSLASH, 19)
            put(KeyEvent.KEYCODE_SEMICOLON, 29)
            put(KeyEvent.KEYCODE_APOSTROPHE, 28)
            put(KeyEvent.KEYCODE_COMMA, 39)
            put(KeyEvent.KEYCODE_PERIOD, 31)
            put(KeyEvent.KEYCODE_SLASH, 30)
            put(KeyEvent.KEYCODE_GRAVE, 22)
            for (f in 0..9) {
                put(KeyEvent.KEYCODE_NUMPAD_0 + f, intArrayOf(15, 13, 14, 5, 20, 12, 4, 10, 11, 3)[f])
            }
            put(KeyEvent.KEYCODE_NUMPAD_DOT, 7)
        }
    }
}
