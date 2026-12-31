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
import androidx.core.os.BundleCompat
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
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

/** Small styled text button reused by the catalogue screen and the Open dialog. */
@Composable
fun ToolButton2(label: String, onClick: () -> Unit) {
    TextButton(onClick = onClick) {
        Text(label)
    }
}

/** What a call that changes the disc of drive A answered ([Native.insert]...), for a toast. */
fun discMessage(answer: String): String =
    if (answer.startsWith("ok:")) "${answer.removePrefix("ok:")} in drive A" else answer.removePrefix("error:")

/**
 * The app's one activity: the emulator (in Rust, see [Native]) on the screen, the media given to it
 * from the file picker or from other apps ("Open with", "Share"), started by themselves.
 */
class MainActivity : ComponentActivity(), Controls {
    override var handle = 0L
        private set
    /**
     * The file being given to the emulator, until it answered. Android may end the activity and
     * make a new one meanwhile (the emulator ended with it: the answer is "no emulator"): it is
     * handed to that one, which loads it again (see [onSaveInstanceState]).
     */
    @Volatile private var loading: Uri? = null
    private var settings by mutableStateOf(Settings())
    private var showSettings by mutableStateOf(false)
    private var showLicences by mutableStateOf(false)
    private var showDiagnostics by mutableStateOf(false)
    private var showCatalogue by mutableStateOf(false)
    /** The phone was found too slow for the CTM: the app says so (once). */
    private var crtDropped by mutableStateOf(false)
    /** A finger on the picture moves the CPC's mouse (or aims the Gunstick). */
    override val mouse: Boolean
        get() = settings.mouse != "none"
    /** Whether a cartridge (CPR, XPR) is inserted: BemuScreen shows the joystick then. */
    override var cartridgeLoaded: Boolean
        get() = _cartridgeLoaded
        set(value) {
            _cartridgeLoaded = value
        }
    private var _cartridgeLoaded = false
    /** Whether the Open dialog (recent files + browser) is shown. */
    private var showOpenDialog by mutableStateOf(false)
    /** Whether the Discs dialog (drive A: the discs at hand) is shown. */
    private var showDiscs by mutableStateOf(false)
    /** Whether the Open dialog is shown to insert a disc in drive A (the CPC runs on). */
    private var showInsertDialog by mutableStateOf(false)
    /**
     * The screen's orientation, remembered: "landscape", "portrait" or "auto" (follows the device).
     * A locked screen otherwise resets it to portrait on the next unlock, even though the phone has
     * not turned: the activity is held in that orientation so the picture, the joystick and the
     * keyboard keep their place.
     */
    private var orientation = "landscape"

    private val picker = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri?.let(::load)
    }

    /** The picker of a disc to insert (its own: Android may make the activity again meanwhile). */
    private val insertPicker = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri?.let(::insert)
    }

    /** The M4's SD card: a folder of the app's on the shared storage, what RulezCharge downloads. */
    private val sdFolder: File
        get() = File(getExternalFilesDir(null) ?: filesDir, "m4sd").apply { mkdirs() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // a steady clock the phone can hold for a long session, rather than a peak that throttles
        // (a phone without the mode ignores it)
        try {
            window.setSustainedPerformanceMode(true)
        } catch (e: Exception) {
            Log.w("bemu", "sustained performance mode: ${e.message}")
        }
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
                    SpeedOverlay(handle)
                }
                if (showDiscs) {
                    DiscsDialog()
                }
                if (showInsertDialog) {
                    OpenDialog(insert = true)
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
                if (showCatalogue) {
                    CatalogueScreen(
                        autorun = settings.autorun,
                        onFile = ::loadDownloaded,
                        onClose = { showCatalogue = false },
                    )
                }
            }
        }
        if (savedInstanceState == null) {
            handleIntent(intent)
        } else {
            BundleCompat.getParcelable(savedInstanceState, PENDING_LOAD, Uri::class.java)?.let(::load)
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        loading?.let { outState.putParcelable(PENDING_LOAD, it) }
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
        groupQuestion?.dismiss()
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

    /** The question of [loadGroup], while it is there. */
    @Volatile
    private var groupQuestion: android.app.AlertDialog? = null

    /**
     * [Native.load] (off the UI thread); of a CRO that holds several cartridges or sets of ROMs, the
     * one the user chooses.
     */
    private fun loadGroup(name: String, bytes: ByteArray): String {
        val answer = Native.load(handle, name, bytes)
        if (!answer.startsWith("groups:")) return answer
        val groups = answer.removePrefix("groups:").lines().map { it.split('\t', limit = 2) }
        val answered = java.util.concurrent.CountDownLatch(1)
        var chosen: String? = null
        runOnUiThread {
            if (isFinishing || isDestroyed) {
                answered.countDown()
                return@runOnUiThread
            }
            groupQuestion = android.app.AlertDialog.Builder(this)
                .setTitle(name)
                .setItems(groups.map { it.last() }.toTypedArray()) { _, index -> chosen = groups[index].first() }
                .setOnDismissListener {
                    groupQuestion = null
                    answered.countDown()
                }
                .show()
        }
        answered.await()
        val told = chosen ?: return "error:$name: none of its groups chosen"
        return if (handle == 0L) "error:$name: closed" else Native.load(handle, "$name#$told", bytes)
    }

    /** The file at [uri] read and given to the emulator, off the UI thread. */
    private fun load(uri: Uri) {
        loading = uri
        thread(name = "bemu-load") {
            val name = displayName(uri)
            // (a content URI's last segment is an opaque "msf:1234", not the name)
            if (isCartridge(name)) runOnUiThread { cartridgeLoaded = true }
            val answer = try {
                val bytes = contentResolver.openInputStream(uri)?.use(::readAtMost)
                if (bytes == null) {
                    "error:$name: unreadable or too big"
                } else {
                    rememberRecent(name, bytes)
                    loadGroup(name, bytes)
                }
            } catch (e: Exception) {
                "error:$name: ${e.message}"
            }
            // the activity ended meanwhile: the next one loads it (see `loading`)
            if (handle == 0L) {
                Log.i("bemu", "load $name: left to the next activity ($answer)")
                return@thread
            }
            loading = null
            // the CI's smoke test reads it (bemu-droid/tests/smoke.sh)
            Log.i("bemu", "load $name: $answer")
            // a game of several discs: the others are one button away
            val discs = if (answer.startsWith("ok:")) DiscsAtHand.parse(Native.discs(handle)).discs.size else 0
            runOnUiThread {
                val message = when {
                    answer.startsWith("error:") -> answer.removePrefix("error:")
                    answer == "ok:" -> name
                    else -> "$name: ${plain(answer.removePrefix("ok:"))}"
                }
                val more = if (discs > 1) "\n$discs discs: change them with Discs" else ""
                Toast.makeText(this, message + more, if (discs > 1) Toast.LENGTH_LONG else Toast.LENGTH_SHORT).show()
            }
        }
    }

    /**
     * The disc at [uri] read and put in drive A, off the UI thread: the CPC runs on, nothing is
     * typed (the next disc of a game).
     */
    private fun insert(uri: Uri) {
        thread(name = "bemu-insert") {
            val name = displayName(uri)
            val answer = try {
                val bytes = contentResolver.openInputStream(uri)?.use(::readAtMost)
                if (bytes == null) {
                    "error:$name: unreadable or too big"
                } else {
                    rememberRecent(name, bytes)
                    Native.insert(handle, name, bytes)
                }
            } catch (e: Exception) {
                "error:$name: ${e.message}"
            }
            Log.i("bemu", "insert $name: $answer")
            runOnUiThread { Toast.makeText(this, discMessage(answer), Toast.LENGTH_SHORT).show() }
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

    private fun isCartridge(name: String) = name.lowercase().let { it.endsWith(".cpr") || it.endsWith(".xpr") || it.endsWith(".cro") }

    /** The compatible extensions the Open dialog offers. */
    private fun isCompatible(name: String): Boolean {
        val l = name.lowercase()
        return l.endsWith(".dsk") || l.endsWith(".zip") || l.endsWith(".sna") || l.endsWith(".cpr") || l.endsWith(".xpr") || l.endsWith(".cro") ||
            l.endsWith(".cdt") || l.endsWith(".tzx") || l.endsWith(".wav") || l.endsWith(".voc") || l.endsWith(".hfe") || l.endsWith(".7z") ||
            l.endsWith(".rar") || l.endsWith(".gz") || l.endsWith(".tgz") || l.endsWith(".ym")
    }

    /**
     * The folder of the recent files: a copy of each file opened. A document picked, or shared by
     * another app, is a URI that Android lets the app read for a while only (and whose name is an
     * opaque "msf:1234"): the copy is what can be loaded again.
     */
    private val recentFolder: File
        get() = File(filesDir, "recent").apply { mkdirs() }

    /** The last files the user opened (copies), most recent first. */
    private fun loadRecentFiles(): List<File> =
        recentFolder.listFiles()?.filter { it.isFile }?.sortedByDescending { it.lastModified() }?.take(MAX_RECENT)
            ?: emptyList()

    /** Keeps a copy of [bytes] as the file [name] most recently opened; the oldest copies go. */
    private fun rememberRecent(name: String, bytes: ByteArray) {
        try {
            // a name from another app: never a path
            val safe = name.substringAfterLast('/').substringAfterLast('\\').ifBlank { "file" }
            val copy = File(recentFolder, safe)
            if (!copy.isFile || copy.length() != bytes.size.toLong() || !copy.readBytes().contentEquals(bytes)) {
                copy.writeBytes(bytes)
            }
            copy.setLastModified(System.currentTimeMillis())
            recentFolder.listFiles()?.sortedByDescending { it.lastModified() }?.drop(MAX_RECENT)?.forEach { it.delete() }
        } catch (e: Exception) {
            Log.w("bemu", "recent file not kept: ${e.message}")
        }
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

    override fun discs() {
        showDiscs = true
    }

    /**
     * Shows the Open dialog: recent files first, then a browser for compatible files. A file opened
     * restarts the CPC with it; with [insert] it is a disc put in drive A, the CPC running on.
     */
    @Composable
    private fun OpenDialog(insert: Boolean = false) {
        val recent = remember { loadRecentFiles() }
        val close = { if (insert) showInsertDialog = false else showOpenDialog = false }
        AlertDialog(
            onDismissRequest = close,
            title = { Text(if (insert) "Insert a disc" else "Open") },
            confirmButton = {},
            text = {
                Column(modifier = Modifier.fillMaxWidth()) {
                    Text(
                        if (insert) {
                            "The disc goes in drive A and the CPC keeps running."
                        } else {
                            "The CPC restarts with the file. For the next disc of a game, use Discs."
                        },
                        fontSize = 13.sp,
                        modifier = Modifier.padding(bottom = 4.dp),
                    )
                    if (recent.isNotEmpty()) {
                        Text("Recent", fontSize = 14.sp, modifier = Modifier.padding(top = 4.dp, bottom = 4.dp))
                        FlowRow {
                            recent.forEach { file ->
                                ToolButton2(file.name) {
                                    close()
                                    if (insert) insert(Uri.fromFile(file)) else load(Uri.fromFile(file))
                                }
                            }
                        }
                        Text("Browse", fontSize = 14.sp, modifier = Modifier.padding(top = 8.dp, bottom = 4.dp))
                    }
                    ToolButton2("Browse files…") {
                        close()
                        (if (insert) insertPicker else picker).launch(arrayOf("*/*"))
                    }
                }
            },
            dismissButton = {
                TextButton(onClick = close) { Text("Cancel") }
            },
        )
    }

    /**
     * Drive A: the discs at hand (those of the archive opened, those inserted since), one tap to
     * put another in the drive while the CPC runs on, as a game of several discs asks; the disc
     * turned over when it has two sides; another disc inserted from a file.
     */
    @Composable
    private fun DiscsDialog() {
        val atHand = remember { DiscsAtHand.parse(Native.discs(handle)) }
        val done = { answer: String ->
            showDiscs = false
            Toast.makeText(this, discMessage(answer), Toast.LENGTH_SHORT).show()
        }
        AlertDialog(
            onDismissRequest = { showDiscs = false },
            title = { Text("Drive A") },
            confirmButton = {},
            text = {
                Column(modifier = Modifier.fillMaxWidth()) {
                    if (atHand.discs.isEmpty()) {
                        Text("No disc at hand.", fontSize = 14.sp)
                    } else {
                        Text(
                            "Tap a disc to put it in the drive. The CPC keeps running.",
                            fontSize = 13.sp,
                            modifier = Modifier.padding(bottom = 4.dp),
                        )
                        atHand.discs.forEachIndexed { index, disc ->
                            ToolButton2(if (disc.inDrive) "▶ ${disc.name} (in the drive)" else disc.name) {
                                done(Native.changeDisc(handle, index))
                            }
                        }
                    }
                    atHand.side?.let { side ->
                        ToolButton2("Turn the disc over (side $side is up)") {
                            val answer = Native.turnDisc(handle)
                            showDiscs = false
                            val message =
                                if (answer.startsWith("ok:")) "Side ${answer.removePrefix("ok:")} is up" else answer.removePrefix("error:")
                            Toast.makeText(this@MainActivity, message, Toast.LENGTH_SHORT).show()
                        }
                    }
                    ToolButton2("Insert another disc…") {
                        showDiscs = false
                        showInsertDialog = true
                    }
                }
            },
            dismissButton = {
                TextButton(onClick = { showDiscs = false }) { Text("Close") }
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

    override fun catalogues() {
        showCatalogue = true
    }

    /**
     * A file a catalogue gave, given to the emulator (called off the main thread): the same answer as
     * [Native.load] ("ok:" and what autorun types, or "error:" and why).
     */
    private fun loadDownloaded(name: String, bytes: ByteArray): String {
        val answer = loadGroup(name, bytes)
        Log.i("bemu", "load $name: $answer")
        if (answer.startsWith("ok:") && isCartridge(name)) cartridgeLoaded = true
        return answer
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
                // A, the main button, is Fire 2: the one of a one-button joystick
                KeyEvent.KEYCODE_BUTTON_A -> Joystick.FIRE2
                KeyEvent.KEYCODE_BUTTON_B -> Joystick.FIRE1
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
        /** The instance state's key for [loading]. */
        private const val PENDING_LOAD = "pending_load"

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

/** A small live reading of the emulation speed (frames/s, % of a real CPC, ms of CPU per frame). */
@Composable
fun SpeedOverlay(handle: Long) {
    var text by remember { mutableStateOf("") }
    LaunchedEffect(handle) {
        while (true) {
            val lines = Native.diagnostics(handle).lines()
            val speed = lines.firstOrNull { it.startsWith("Emulation:") }?.removePrefix("Emulation: ")
            val cpu = lines.firstOrNull { it.startsWith("CPU emulation:") }?.removePrefix("CPU emulation: ")
            text = if (speed == null) "" else "$speed\n$cpu"
            delay(1000)
        }
    }
    if (text.isNotEmpty()) {
        Text(
            text,
            color = Color.Yellow,
            fontSize = 10.sp,
            modifier = Modifier
                // clear of the notch and the rounded corners
                .windowInsetsPadding(WindowInsets.displayCutout.union(WindowInsets.statusBars).union(WindowInsets.systemBars))
                .padding(start = 12.dp, top = 4.dp)
                .background(Color(0x88000000))
                .padding(2.dp),
        )
    }
}
