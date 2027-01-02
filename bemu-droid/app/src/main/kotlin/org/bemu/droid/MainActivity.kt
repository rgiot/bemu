package org.bemu.droid

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.pm.ActivityInfo
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.util.Log
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.WindowManager
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.core.os.BundleCompat
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.FileProvider
import androidx.core.content.IntentCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.delay
import kotlin.concurrent.thread
import java.io.File
import java.time.LocalDate
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/** Small styled text button reused by the catalogue screen and the Open dialog. */
@Composable
fun ToolButton2(label: String, onClick: () -> Unit) {
    TextButton(onClick = onClick) {
        Text(label)
    }
}

/** What a call that changes the disc of drive A answered ([Native.insert]...), for a toast. */
fun discMessage(answer: String): Said =
    if (answer.startsWith("ok:")) Said(R.string.in_drive, listOf(answer.removePrefix("ok:"))) else reasonOf(answer)

/**
 * The app's one activity: the emulator (in Rust, see [Native]) on the screen, the media given to it
 * from the file picker or from other apps ("Open with", "Share"), started by themselves.
 */
class MainActivity : ComponentActivity(), PlayerActions, PanelActions, HomeActions {
    private var handle = 0L

    /**
     * The file being given to the emulator, until it answered. Android may end the activity and
     * make a new one meanwhile (the emulator ended with it: the answer is "no emulator"): it is
     * handed to that one, which loads it again (see [onSaveInstanceState]).
     */
    @Volatile private var loading: Uri? = null
    /** The settings on the machine there is: a program saved comes back on its own. */
    private var settings by mutableStateOf(Settings())
    private var running by mutableStateOf(Running("6128"))
    /** The settings the user chose, those of every program started. */
    private var chosen = Settings()
    /** The home screen is shown, the CPC waiting behind it. */
    private var home by mutableStateOf(false)
    /** How many things are being done: a program started, or one left being saved... */
    private var tasks by mutableIntStateOf(0)
    private val busy: Boolean get() = tasks > 0
    private val library by lazy { Library(File(filesDir, "library")) }
    private val games by lazy { Games.load(this) }
    /** What is known of the program running. */
    private val game: Game? by derivedStateOf { program?.let(games::of) }
    /** The settings with the touch controls of the program running: placed for it, or its game's keys added. */
    private val played: Settings by derivedStateOf {
        settings.copy(
            landscape = program?.landscape ?: game?.on(settings.landscape, true) ?: settings.landscape,
            portrait = program?.portrait ?: game?.on(settings.portrait, false) ?: settings.portrait,
        )
    }
    private var programs by mutableStateOf(emptyList<Program>())
    /**
     * The program (its id) whose machine the emulator has; null: none's. [program], the one of the screen, may be
     * another for a moment: a machine is only saved as the one it is.
     */
    @Volatile private var inside: String? = null
    /** Programs are left, saved and started here, one thing at a time. */
    private val worker = Executors.newSingleThreadExecutor()
    /** The saves are shown, to save (true) or to go back to one. */
    private var slots by mutableStateOf<Boolean?>(null)
    private var showSettings by mutableStateOf(false)
    private var showLicences by mutableStateOf(false)
    private var showDiagnostics by mutableStateOf(false)
    /** The catalogues are shown, this shelf first. */
    private var catalogue by mutableStateOf<Shelf?>(null)
    /** What was touched on the home screen: its sheet is shown. */
    private var found by mutableStateOf<Found?>(null)
    private val latest by lazy { LatestDemos(File(filesDir, "latest-demos")) }
    /** A call, or another app's sound: the CPC waits, its menu shown. */
    private val sound by lazy {
        SoundFocus(this) {
            runFast(false)
            showPanel = true
        }
    }
    /** The phone was found too slow for the CTM: the app says so (once). */
    private var monitorDropped by mutableStateOf<String?>(null)
    /** The panel over the game: the CPC waits behind it. */
    private var showPanel by mutableStateOf(false)
    /** The CPC's keyboard is on the screen. */
    private var keyboard by mutableStateOf(false)
    /** The touch controls are being placed. */
    private var editing by mutableStateOf(false)
    /** A gamepad was used last, rather than the screen. */
    private var gamepad by mutableStateOf(false)
    /** The CPC runs as fast as the phone can. */
    private var fast by mutableStateOf(false)
    /** The video being made of the CPC. */
    private var film by mutableStateOf<Film?>(null)
    /** The demos are shown one after the other. */
    private var show by mutableStateOf<Show?>(null)
    private var showing: Job? = null
    /** The program running; null: the CPC was only switched on. */
    private var program by mutableStateOf<Program?>(null)
    /** The joystick is wanted on the screen: as chosen for the program, or for all of them. */
    private val joystickShown: Boolean get() = program?.joystick ?: settings.joystick
    /** The app is in front. */
    private var resumed = false
    /** Something covers the game: the CPC waits, and the keys are not for it. */
    private val covered: Boolean
        get() = home || showPanel || overHome || editing || rewinding != null
    /** Another screen is over the home screen, or over the game. */
    private val overHome: Boolean get() = showSettings || showLicences || catalogue != null || found != null
    /** The player goes back in time, the CPC paused. */
    private var rewinding by mutableStateOf<Rewinding?>(null)
    /** The button of a gamepad that goes back while it is held. */
    private var rewindHeld: Job? = null
    /** Whether the Discs dialog (drive A: the discs at hand) is shown. */
    private var showDiscs by mutableStateOf(false)
    /** Whether a disc to insert in drive A is being chosen (the CPC runs on). */
    private var showInsertDialog by mutableStateOf(false)

    private val picker = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri?.let(::load)
    }

    /** The picker of a disc to insert (its own: Android may make the activity again meanwhile). */
    private val insertPicker = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri?.let(::insert)
    }

    private val backupWriter = registerForActivityResult(ActivityResultContracts.CreateDocument("application/zip")) { uri ->
        uri?.let(::writeBackup)
    }

    private val backupReader = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri?.let(::readBackup)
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
        chosen = Settings.load(this)
        settings = chosen
        applyOrientation()
        Licences.preload(this)
        val stateFolder = File(filesDir, "state")
        // a machine saved comes back only when Android ended the app and brings the screen back;
        // a launch by the user (or after an update) starts a new one
        if (savedInstanceState == null) stateFolder.deleteRecursively()
        handle = Native.create(this, settings.toEngineJson(), sdFolder.absolutePath, stateFolder.absolutePath)
        if (handle == 0L) {
            Toast.makeText(this, R.string.no_emulator, Toast.LENGTH_LONG).show()
        }
        if (settings.keepMonitor) Native.keepCrt(handle)
        // (a few files of the versions before, once)
        try {
            library.migrate(File(filesDir, "recent"))
        } catch (e: Exception) {
            Log.w("bemu", "recent files left: ${e.message}")
        }
        programs = library.programs()
        showShortcuts()
        home = savedInstanceState?.getBoolean(HOME) ?: (mediaOf(intent) == null)
        // Android ended the app: the program that ran is back
        savedInstanceState?.getString(PROGRAM)?.let(library::find)?.let { left ->
            val answer = Native.loadFrom(handle, left.auto.path, false)
            if (answer.startsWith("ok:")) {
                settings = chosen.withMachineOf(answer.removePrefix("ok:"))
                program = left
                inside = left.id
            } else {
                home = true
            }
        }
        seeMachine()
        setContent {
            val language = settings.language()
            val legends = remember(language) { parseKeyLegends(Native.keyLegends(language)) }
            LaunchedEffect(covered, settings.audio) { play() }
            MaterialTheme(colorScheme = BEMU_COLORS) {
                // Back never leaves a program by surprise: it opens the panel, which has Quit
                BackHandler(enabled = !home) {
                    when {
                        editing -> controlsPlaced()
                        rewinding != null -> stopRewind(keep = false)
                        keyboard -> hideKeyboard()
                        else -> showPanel = !showPanel
                    }
                }
                CompositionLocalProvider(LocalVibrate provides settings.vibrate, LocalKeyLegends provides legends) {
                    var speed by remember { mutableStateOf("") }
                    LaunchedEffect(fast) {
                        speed = ""
                        while (fast) {
                            delay(500)
                            Native.diagnostics(handle).removePrefix("Fast forward: ").toFloatOrNull()?.let { speed = "%.1f".format(resources.spoken(), it) }
                        }
                    }
                    var filmSeconds by remember { mutableStateOf(0) }
                    LaunchedEffect(film) {
                        while (true) {
                            filmSeconds = film?.seconds ?: break
                            delay(250)
                        }
                    }
                    PlayerScreen(
                        PlayerView(played, running, joystickShown, keyboard, editing, gamepad, if (fast) speed else null, game, film?.let { filmSeconds }, show?.shown?.entry, show?.skipped == true),
                        this,
                    ) { modifier -> EmulatorSurface(handle, settings.mouse != "none", modifier) }
                    if (settings.speed) SpeedOverlay(handle)
                    if (home) {
                        var demos by remember { mutableStateOf(emptyList<Found>()) }
                        LaunchedEffect(settings.offer) {
                            if (!settings.offer) return@LaunchedEffect
                            demos = withContext(Dispatchers.IO) { latest.kept() }
                            demos = withContext(Dispatchers.IO) { latest.now() }
                        }
                        val offered = remember(programs) { games.offered(programs, LocalDate.now().toEpochDay()) }
                        val catalogues = remember { Catalogues(games) }
                        HomeScreen(programs, busy, this, if (settings.offer) Offer(demos, offered, catalogues, games::of, awaited = show != null) else null)
                    }
                    if (showPanel) {
                        val discs = remember { DiscsAtHand.parse(Native.discs(handle)).discs }
                        PlayerPanel(program?.title, discs.isNotEmpty() || program == null, joystickShown, settings, this, filmed = film != null, show = show != null)
                    }
                    rewinding?.let { past ->
                        RewindBar(
                            past,
                            onBack = { rewinding = rewinding?.to(it) },
                            show = { if (rewindHeld == null) seek(it) },
                            onPlay = { stopRewind(keep = true) },
                            onCancel = { stopRewind(keep = false) },
                        )
                    }
                }
                if (showDiscs) {
                    DiscsDialog()
                }
                if (showInsertDialog) {
                    InsertDialog()
                }
                slots?.let { saving ->
                    program?.let { SlotsDialog(it, saving, { slot -> slotChosen(it, slot, saving) }, { slots = null }) }
                }
                if (showSettings) {
                    SettingsScreen(
                        applied = settings,
                        onApply = ::applySettings,
                        onLicences = { showLicences = true },
                        onDiagnostics = {
                            // (measured while the CPC runs: back to it)
                            showSettings = false
                            showDiagnostics = true
                        },
                        onClose = { showSettings = false },
                        backup = BackupActions(
                            busy,
                            write = { backupWriter.launch("bemu-${LocalDate.now()}.zip") },
                            read = { backupReader.launch(arrayOf("*/*")) },
                        ),
                    )
                }
                if (showLicences) {
                    LicencesScreen(onClose = { showLicences = false })
                }
                if (showDiagnostics) {
                    var report by remember { mutableStateOf("") }
                    LaunchedEffect(handle) {
                        while (true) {
                            report = resources.report(Native.diagnostics(handle))
                            delay(1000)
                        }
                    }
                    AlertDialog(
                        onDismissRequest = { showDiagnostics = false },
                        title = { Text(stringResource(R.string.diagnostics)) },
                        text = { Text(report, Modifier.verticalScroll(rememberScrollState())) },
                        confirmButton = {
                            TextButton(onClick = {
                                val clipboard = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                                clipboard.setPrimaryClip(ClipData.newPlainText("bemu diagnostics", report))
                                Toast.makeText(this, R.string.copied, Toast.LENGTH_SHORT).show()
                            }) { Text(stringResource(R.string.copy)) }
                        },
                        dismissButton = {
                            TextButton(onClick = { showDiagnostics = false }) { Text(stringResource(R.string.close)) }
                        },
                    )
                }
                // the emulator tells when the phone is too slow for the CTM
                LaunchedEffect(Unit) {
                    while (true) {
                        delay(1000)
                        if (Native.takeCrtDropped(handle)) {
                            monitorDropped = settings.monitor
                            keep(settings.copy(monitor = "raw"))
                        }
                    }
                }
                monitorDropped?.let { monitor ->
                    Notice(stringResource(R.string.crt_dropped), stringResource(R.string.crt_keep), onEnd = { monitorDropped = null }) {
                        Native.keepCrt(handle)
                        keep(settings.copy(monitor = monitor, keepMonitor = true))
                    }
                }
                catalogue?.let { shelf -> CatalogueScreen(shelf, games, onFile = ::loadDownloaded, onClose = { catalogue = null }) }
                found?.let { FoundScreen(it, games, onFile = ::loadDownloaded, onClose = { found = null }) }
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
        outState.putString(PROGRAM, program?.id)
        outState.putBoolean(HOME, home)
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
        resumed = true
        play()
        // (a video that ended while the app was away, its activity maybe another)
        videos.listFiles()?.find { it.extension == "mp4" && System.currentTimeMillis() - it.lastModified() in 0..AWAY }
            ?.takeIf { !File(videos, GIVEN).exists() }?.let(::shareVideo)
    }

    override fun onStop() {
        // in the background Android may end the app: the machine comes back as it was (not as the past shown)
        stopRewind(keep = false)
        film?.stop()
        val running = program
        when {
            running != null -> if (inside == running.id) saveTo(running.auto) else null
            home || inside != null -> null
            else -> Native.save(handle)
        }?.let { Log.w("bemu", "not saved: $it") }
        super.onStop()
    }

    override fun onPause() {
        window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        resumed = false
        play()
        super.onPause()
    }

    override fun onDestroy() {
        groupQuestion?.dismiss()
        // (what the worker does ends first: a handle destroyed is not to be used)
        worker.shutdown()
        worker.awaitTermination(2, TimeUnit.SECONDS)
        // (it ends by itself, its emulator gone)
        film = null
        if (handle != 0L) {
            Native.destroy(handle)
            handle = 0L
        }
        super.onDestroy()
    }

    /** The CPC runs, and has the phone's sound, unless something covers it or the app is away. */
    private fun play() {
        val runs = resumed && !covered
        if (!runs) letGo()
        sound.hold(runs && settings.audio)
        Native.pause(handle, !runs)
    }

    /** Nothing is held any more: what is let go while the CPC waits is not told. */
    private fun letGo() {
        pads.letGo()
        joystick(0)
        Native.joystick(handle, 1, 0)
        Native.releaseKeys(handle)
        if (fastHeld) runFast(false)
        fastHeld = false
    }

    private fun fullScreen() {
        WindowCompat.getInsetsController(window, window.decorView).apply {
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
    }

    private fun handleIntent(intent: Intent?) {
        Shortcuts.program(intent)?.let { return asked(it) }
        mediaOf(intent)?.let(::load)
    }

    /** The program [id] touched on the phone's home screen: it comes back, unless it is there already. */
    private fun asked(id: String) {
        val asked = library.find(id) ?: return Toast.makeText(this, R.string.program_gone, Toast.LENGTH_SHORT).show()
        if (program?.id == id) {
            showPanel = false
            showSettings = false
            catalogue = null
            found = null
            return
        }
        // (the one that runs is kept first)
        if (program != null) home()
        resume(asked)
    }

    /** The last programs under the app's icon. */
    private fun showShortcuts() {
        val last = programs
        thread(name = "bemu-shortcuts") { Shortcuts.last(this, last, ::pictureOf) }
    }

    /** The picture of [program] at hand: the game's own, or what it showed. */
    private fun pictureOf(program: Program) = games.of(program)?.let { Pictures.known(Games.SOURCE, it.id) } ?: Shortcuts.left(program)

    /** The file another app gives. */
    private fun mediaOf(intent: Intent?): Uri? = when (intent?.action) {
        Intent.ACTION_VIEW -> intent.data
        Intent.ACTION_SEND -> IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
        else -> null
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
                .setItems(groups.map { resources.group(it.last()) }.toTypedArray()) { _, index -> chosen = groups[index].first() }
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
        work {
            val name = displayName(uri)
            val answer = try {
                val bytes = contentResolver.openInputStream(uri)?.use(::readAtMost)
                if (bytes == null) "error:$name: unreadable or too big" else start(name, bytes)
            } catch (e: Exception) {
                "error:$name: ${e.message}"
            }
            // the activity ended meanwhile: the next one loads it (see `loading`)
            if (isDestroyed || handle == 0L) {
                Log.i("bemu", "load $name: left to the next activity ($answer)")
                return@work
            }
            loading = null
            told(name, answer)
        }
    }

    /**
     * The disc at [uri] read and put in drive A, off the UI thread: the CPC runs on, nothing is
     * typed (the next disc of a game).
     */
    private fun insert(uri: Uri) = insert(displayName(uri)) { contentResolver.openInputStream(uri)?.use(::readAtMost) }

    private fun insert(name: String, read: () -> ByteArray?) {
        thread(name = "bemu-insert") {
            val answer = try {
                val bytes = read()
                if (bytes == null) {
                    "error:$name: unreadable or too big"
                } else {
                    Native.insert(handle, name, bytes)
                }
            } catch (e: Exception) {
                "error:$name: ${e.message}"
            }
            Log.i("bemu", "insert $name: $answer")
            runOnUiThread {
                showPanel = false
                Toast.makeText(this, resources.say(discMessage(answer)), Toast.LENGTH_SHORT).show()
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
        return uri.lastPathSegment?.substringAfterLast('/') ?: getString(R.string.file)
    }

    /** The library and the settings written at [uri]. */
    private fun writeBackup(uri: Uri) = work {
        // (the program that runs, as it is now)
        program?.let(::leave)
        val said = try {
            val count = checkNotNull(contentResolver.openOutputStream(uri, "wt")) { "cannot be written" }.use { Backup.write(library, chosen, it, File(filesDir, "backup")) }
            Said(R.string.backup_written, listOf("$count"))
        } catch (e: Exception) {
            Log.w("bemu", "no backup: $e")
            try {
                // (a part of one is of no use)
                DocumentsContract.deleteDocument(contentResolver, uri)
            } catch (e: Exception) {
                Log.w("bemu", "a part of a backup is left: $e")
            }
            Said(R.string.backup_failed)
        }
        runOnUiThread { Toast.makeText(this, resources.say(said), Toast.LENGTH_LONG).show() }
    }

    /** What the backup at [uri] holds added to the library, and its settings taken. */
    private fun readBackup(uri: Uri) = work {
        // (the program left behind the home screen is saved already: not to be saved again over what comes)
        if (program == null) inside = null
        var said = R.string.backup_refused
        val brought = try {
            checkNotNull(contentResolver.openInputStream(uri)) { "unreadable" }.use { Backup.read(it, library, File(filesDir, "backup")) }
        } catch (e: Exception) {
            Log.w("bemu", "backup not read: $e")
            if (e is Backup.Partly) said = R.string.backup_partly
            null
        }
        runOnUiThread {
            programs = library.programs()
            showShortcuts()
            if (brought == null) return@runOnUiThread Toast.makeText(this, said, Toast.LENGTH_LONG).show()
            brought.settings?.let(::takeSettings)
            showSettings = false
            Toast.makeText(this, getString(R.string.backup_brought, "${brought.programs}"), Toast.LENGTH_LONG).show()
        }
    }

    /** The user's settings are now [new], of another phone; the machine of the program that runs stays. */
    private fun takeSettings(new: Settings) {
        // (whether this phone is fast enough is its own matter)
        val theirs = new.copy(keepMonitor = chosen.keepMonitor)
        val now = if (program == null) theirs else theirs.withMachineOf(settings.toEngineJson())
        Native.configure(handle, now.toEngineJson())?.let {
            Log.w("bemu", "settings not taken: $it")
            return
        }
        chosen = theirs
        chosen.save(this)
        settings = now
        seeMachine()
        applyOrientation()
    }

    /** Applied, and saved unless the emulator refuses them (it says why). */
    private fun applySettings(new: Settings) {
        val engine = new.toEngineJson()
        val error = if (engine == settings.toEngineJson()) null else Native.configure(handle, engine)
        if (error != null) {
            Toast.makeText(this, resources.reason(error), Toast.LENGTH_LONG).show()
        } else {
            keep(new)
            seeMachine()
            applyOrientation()
        }
    }

    /**
     * The settings are now [new]. The machine of a program saved is not the user's choice, unless they
     * change it; the model, the CRTC and the RAM changed while a program runs are for it alone.
     */
    private fun keep(new: Settings) {
        val running = program
        if (running != null && new.machine != settings.machine) program = library.machine(running, new.machine) ?: running
        chosen = chosen.choosing(settings, new).on(if (running == null) new.machine else chosen.machine)
        settings = new
        chosen.save(this)
    }

    /** [now] runs (null: nothing, the CPC alone) on the machine of [machine]: nothing over it. */
    private fun started(now: Program?, machine: Settings, ofShow: Show? = null) {
        if (isDestroyed) return
        if (ofShow != null && ofShow !== show) {
            // (the show ended meanwhile: what the screen has is back)
            program?.let { back(it, it.auto) }
            return
        }
        if (ofShow == null) endShow()
        film?.stop()
        program = now
        settings = machine
        seeMachine()
        programs = library.programs()
        fast = false
        Native.fast(handle, false)
        home = false
        rewindHeld?.cancel()
        rewindHeld = null
        rewinding = null
        showPanel = false
        showSettings = false
        showLicences = false
        catalogue = null
        found = null
    }

    /** What runs now: a cartridge chooses its machine. */
    private fun seeMachine() {
        running = Running.parse(Native.machine(handle), settings.model)
        Native.hurry(handle, settings.waits(program?.game ?: (game != null)))
    }

    // what the playing screen asks

    override fun panel() {
        showPanel = true
    }

    override fun showKeyboard() {
        showPanel = false
        Native.releaseKeys(handle)
        keyboard = true
    }

    override fun hideKeyboard() {
        keyboard = false
        Native.releaseKeys(handle)
    }

    /** The keys the joystick holds, for a game that reads none (see [Game.stick]). */
    private var stickKeys = emptySet<Int>()

    /** The joystick of the screen or of a gamepad: the game's, or the keys that stand for it. */
    override fun joystick(bits: Int) {
        val stick = game?.takeIf { it.stick.isNotEmpty() }
        val keys = stick?.held(bits).orEmpty()
        (stickKeys - keys).forEach { Native.key(handle, it, false) }
        (keys - stickKeys).forEach { Native.key(handle, it, true) }
        stickKeys = keys
        Native.joystick(handle, 0, if (stick == null) bits else 0)
    }

    /** What the gamepad [device] holds, told to the CPC. */
    private fun played(device: Int) {
        gamepad = true
        val player = pads.player(device)
        if (player == 0) joystick(pads.held(0)) else Native.joystick(handle, player, pads.held(player))
    }

    /** The gamepad [device] is about to be used: a second one is told whose it is. */
    private fun meet(device: Int) {
        if (pads.isNew(device) && pads.player(device) > 0) Toast.makeText(this, R.string.second_gamepad, Toast.LENGTH_SHORT).show()
    }

    override fun key(number: Int, down: Boolean) = Native.key(handle, number, down)

    override fun normalSpeed() = runFast(false)

    private fun runFast(on: Boolean) {
        if (fast == on) return
        fast = on
        Native.fast(handle, on)
    }

    override fun layout(landscape: Boolean, layout: ControlLayout) {
        // (saved once they are placed, not at each move of the finger)
        program?.takeIf { game != null || it.landscape != null || it.portrait != null }?.let {
            program = if (landscape) it.copy(landscape = layout) else it.copy(portrait = layout)
            return
        }
        settings = if (landscape) settings.copy(landscape = layout) else settings.copy(portrait = layout)
    }

    override fun controlsPlaced() {
        editing = false
        // (a game with keys of its own has its own places)
        program?.takeIf { it.landscape != null || it.portrait != null }?.let {
            program = library.placed(it, it.landscape, it.portrait) ?: it
            return
        }
        keep(settings)
    }

    override fun touched() {
        gamepad = false
    }

    // what the panel asks

    override fun resume() {
        showPanel = false
    }

    override fun fastForward() {
        showPanel = false
        runFast(!fast)
    }

    override fun rewind() {
        showPanel = false
        if (!startRewind()) Toast.makeText(this, R.string.rewind_nothing, Toast.LENGTH_SHORT).show()
    }

    /** The CPC stops, its last minutes there to go back to; false: there are none yet. */
    private fun startRewind(): Boolean {
        runFast(false)
        keyboard = false
        // (at once: a frame run after the first step back would make another future)
        Native.pause(handle, true)
        rewinding = Rewinding.of(Native.past(handle))
        // (what was held is not in the past)
        if (rewinding != null) letGo() else play()
        return rewinding != null
    }

    /** The CPC runs on, from the moment shown ([keep]) or from the one it was stopped at. */
    private fun stopRewind(keep: Boolean) {
        rewindHeld?.cancel()
        rewindHeld = null
        synchronized(seeking) {
            val past = rewinding ?: return
            rewinding = null
            // (the slider may be ahead of the picture)
            Native.goBack(handle, if (keep) past.ago else 0f)
        }
        // (a button let go at once: nothing was seen to cover the CPC)
        play()
    }

    private val seeking = Any()

    /** The moment [past] shown, off the main thread; not once the CPC runs on ([stopRewind]). */
    private fun seek(past: Rewinding) = synchronized(seeking) {
        if (rewinding != null) Native.goBack(handle, past.ago)
    }

    /** A gamepad's button goes back, faster than time went, and the CPC runs from where it is let go. */
    private fun holdRewind(down: Boolean) {
        if (!down) return stopRewind(keep = true)
        if (rewinding != null || !startRewind()) return
        rewindHeld = lifecycleScope.launch {
            while (true) {
                val past = rewinding?.takeIf { it.back < it.steps }?.let { it.to(it.back + 1) } ?: break
                withContext(Dispatchers.IO) { seek(past) }
                rewinding = past
                delay(REWIND_STEP)
            }
        }
    }

    override fun editControls() {
        showPanel = false
        keyboard = false
        // (placed, they are wanted)
        if (!joystickShown) showJoystick(true)
        editing = true
    }

    override fun showJoystick(shown: Boolean) {
        showPanel = false
        val running = program
        if (running == null) keep(settings.copy(joystick = shown)) else program = library.joystick(running, shown) ?: running
    }

    override fun home() {
        endShow()
        showPanel = false
        keyboard = false
        runFast(false)
        film?.stop()
        home = true
        val left = program ?: return
        program = null
        settings = chosen
        work {
            leave(left)
            runOnUiThread {
                programs = library.programs()
                showShortcuts()
            }
        }
    }

    override fun save() {
        slots = true
    }

    override fun load() {
        slots = false
    }

    private fun slotChosen(program: Program, slot: Int, saving: Boolean) {
        slots = null
        showPanel = false
        if (!saving) return back(program, program.slot(slot))
        work {
            val error = if (inside == program.id) saveTo(program.slot(slot)) else "error:"
            runOnUiThread { Toast.makeText(this, error?.let(resources::reason) ?: getString(R.string.saved, slot), Toast.LENGTH_SHORT).show() }
        }
    }

    // what the home screen asks

    override fun resume(program: Program) =
        if (Program.saved(program.auto)) back(program, program.auto) else restart(program, original = true)

    override fun restart(program: Program, original: Boolean) = work {
        // its discs as the CPC wrote them are in the machine left last; a program that does not
        // start from a disc is started from its file
        if (!original && Program.saved(program.auto)) {
            val machine = chosen.on(program).tried(games.of(program) != null)
            inside = null
            val answer = afresh(machine) ?: Native.loadFrom(handle, program.auto.path, true)
            Log.i("bemu", "restart ${program.file}: ${answer.take(40)}")
            if (answer.startsWith("ok:")) {
                inside = program.id
                library.opened(program)
                return@work runOnUiThread { started(program, machine) }
            }
        }
        told(program.file, start(program.file, program.medium.readBytes()))
    }

    override fun favourite(program: Program, favourite: Boolean) {
        library.favourite(program, favourite)
        programs = library.programs()
    }

    override fun remove(program: Program) {
        library.remove(program)
        programs = library.programs()
        Shortcuts.removed(this, program)
        showShortcuts()
    }

    override fun rename(program: Program, title: String) {
        library.rename(program, title)
        programs = library.programs()
        showShortcuts()
    }

    override val pin: ((Program) -> Unit)? by lazy {
        if (Shortcuts.canPin(this)) { program -> Shortcuts.pin(this, program, pictureOf(program)) } else null
    }

    override fun openFile() = picker.launch(arrayOf("*/*"))

    override fun basic() = work {
        inside = null
        val error = afresh(chosen)
        runOnUiThread {
            if (error != null) Toast.makeText(this, resources.reason(error), Toast.LENGTH_LONG).show() else started(null, chosen)
        }
    }

    /** [task] on the worker, the home screen waiting. */
    private fun work(task: () -> Unit) {
        if (worker.isShutdown) return
        tasks++
        worker.execute {
            try {
                task()
            } catch (e: Exception) {
                Log.w("bemu", "$e")
                runOnUiThread { Toast.makeText(this, R.string.failed, Toast.LENGTH_LONG).show() }
            }
            runOnUiThread { tasks-- }
        }
    }

    /** [program] as it was saved in [folder]; started from its file if that cannot be read any more. */
    private fun back(program: Program, folder: File) = work {
        val answer = Native.loadFrom(handle, folder.path, false)
        Log.i("bemu", "back ${program.file}: ${answer.take(40)}")
        if (answer.startsWith("ok:")) {
            inside = program.id
            library.opened(program)
            runOnUiThread { started(program, chosen.withMachineOf(answer.removePrefix("ok:"))) }
        } else {
            runOnUiThread { Toast.makeText(this, R.string.not_restored, Toast.LENGTH_LONG).show() }
            if (folder == program.auto) told(program.file, start(program.file, program.medium.readBytes()))
        }
    }

    /** The machine there is saved in [folder]; null, or why not. */
    private fun saveTo(folder: File): String? = synchronized(library.saves) { Native.saveTo(handle, folder.path) }

    /** The machine of [program], if it still is there, kept for when it is asked again. */
    private fun leave(program: Program) {
        if (inside != program.id) return
        saveTo(program.auto)?.let { Log.w("bemu", "${program.file} not saved: $it") }
    }

    /** A CPC of these [settings], with nothing in it: null, or "error:" and why not. */
    private fun afresh(settings: Settings): String? = Native.afresh(handle, settings.toEngineJson())?.let { "error:$it" }

    /**
     * The file [name] put in the library and started on a CPC of its own, off the UI thread; the
     * program that ran is saved first, and back if the file cannot be started. Its CPC is the one the
     * user chose for it, or of the model it is made for, by [about] now or before. [ofShow]: for that
     * show, unless it ended. As [Native.load].
     */
    @Synchronized
    private fun start(name: String, bytes: ByteArray, about: About? = null, ofShow: Show? = null): String {
        if (ofShow != null && ofShow !== show) return "error:$name: not any more"
        val known = library.holding(bytes)
        val demo = about?.watched ?: (known?.game == false)
        val listed = !demo && games.find(about?.title ?: known?.title ?: name, name) != null
        val machine = (known?.machine?.let(chosen::on) ?: chosen.on(about?.model ?: known?.model)).tried(listed)
        val left = inside?.let(library::find)
        left?.let(::leave)
        inside = null
        val answer = afresh(machine) ?: loadGroup(name, bytes)
        val new = try {
            if (answer.startsWith("ok:")) library.add(name, bytes, about = about) else null
        } catch (e: Exception) {
            Log.w("bemu", "$name not kept: $e")
            null
        }
        if (new != null) {
            inside = new.id
            runOnUiThread { started(new, machine, ofShow) }
            return answer
        }
        if (left != null && Native.loadFrom(handle, left.auto.path, false).startsWith("ok:")) inside = left.id
        return if (answer.startsWith("ok:")) "error:$name: cannot be kept" else answer
    }

    /** Says what the file [name] answered. */
    private fun told(name: String, answer: String) {
        // the CI's smoke test reads it (bemu-droid/tests/smoke.sh)
        Log.i("bemu", "load $name: $answer")
        // a game of several discs: the others are one button away
        val discs = if (answer.startsWith("ok:")) DiscsAtHand.parse(Native.discs(handle)).discs.size else 0
        runOnUiThread {
            val message = when {
                answer.startsWith("error:") -> resources.reason(answer)
                answer == "ok:" -> name
                else -> getString(R.string.field_value, name, plain(answer.removePrefix("ok:")))
            }
            if (!answer.startsWith("ok:") && program == null) home = true
            val more = if (discs > 1) "\n" + getString(R.string.more_discs, discs) else ""
            Toast.makeText(this, message + more, if (discs > 1) Toast.LENGTH_LONG else Toast.LENGTH_SHORT).show()
        }
    }

    override fun apply(settings: Settings) = applySettings(settings)

    /** The picture the CPC shows, given to another app. */
    override fun sharePicture() {
        val file = shared("pictures", "png")
        thread(name = "bemu-picture") {
            val shared = try {
                Native.picture(handle)?.let { file.apply { writeBytes(it) } }
            } catch (e: Exception) {
                Log.w("bemu", "picture not shared: ${e.message}")
                null
            }
            runOnUiThread {
                if (shared == null) {
                    Toast.makeText(this, R.string.screenshot_none, Toast.LENGTH_SHORT).show()
                } else {
                    share(shared, "image/png")
                }
            }
        }
    }

    override fun film() {
        showPanel = false
        film?.let { return it.stop() }
        runFast(false)
        film = Film(handle, shared(VIDEOS, "mp4")) { one, whole ->
            runOnUiThread {
                film = null
                when {
                    !whole -> Toast.makeText(this, R.string.film_none, Toast.LENGTH_LONG).show()
                    resumed -> shareVideo(one.file)
                }
            }
        }
    }

    private val videos: File get() = File(cacheDir, VIDEOS)

    private fun shareVideo(file: File) {
        // (once)
        File(videos, GIVEN).createNewFile()
        share(file, "video/mp4")
    }

    /** The file of a [kind] to share, named as the program; the one shared before goes. */
    private fun shared(kind: String, extension: String): File {
        val name = (program?.title ?: "bemu").replace(Regex("[^\\p{L}\\p{N} ._()-]"), "_").take(80)
        val folder = File(cacheDir, kind).apply {
            deleteRecursively()
            mkdirs()
        }
        return File(folder, "$name.$extension")
    }

    /** [file], of the MIME [type], given to another app. */
    private fun share(file: File, type: String) {
        val uri = FileProvider.getUriForFile(this, "$packageName.files", file)
        val send = Intent(Intent.ACTION_SEND)
            .setType(type)
            .putExtra(Intent.EXTRA_STREAM, uri)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        // (the chooser gives the right to read the file through its clip)
        send.clipData = ClipData.newRawUri(null, uri)
        startActivity(Intent.createChooser(send, null))
    }

    override fun discs() {
        showDiscs = true
    }

    /** A disc to put in drive A, the CPC running on: one of the last programs, or a file. */
    @Composable
    private fun InsertDialog() {
        val close = { showInsertDialog = false }
        AlertDialog(
            onDismissRequest = close,
            title = { Text(stringResource(R.string.insert_disc)) },
            confirmButton = {},
            text = {
                Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState())) {
                    Text(stringResource(R.string.insert_hint), fontSize = 13.sp, modifier = Modifier.padding(bottom = 4.dp))
                    ToolButton2(stringResource(R.string.browse_files)) {
                        close()
                        insertPicker.launch(arrayOf("*/*"))
                    }
                    programs.take(MAX_RECENT).forEach { one ->
                        ToolButton2(one.title) {
                            close()
                            insert(one.file) { one.medium.readBytes() }
                        }
                    }
                }
            },
            dismissButton = { TextButton(onClick = close) { Text(stringResource(R.string.cancel)) } },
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
            showPanel = false
            Toast.makeText(this, resources.say(discMessage(answer)), Toast.LENGTH_SHORT).show()
        }
        AlertDialog(
            onDismissRequest = { showDiscs = false },
            title = { Text(stringResource(R.string.drive_a)) },
            confirmButton = {},
            text = {
                Column(modifier = Modifier.fillMaxWidth()) {
                    if (atHand.discs.isEmpty()) {
                        Text(stringResource(R.string.no_disc), fontSize = 14.sp)
                    } else {
                        Text(
                            stringResource(R.string.discs_hint),
                            fontSize = 13.sp,
                            modifier = Modifier.padding(bottom = 4.dp),
                        )
                        atHand.discs.forEachIndexed { index, disc ->
                            ToolButton2(if (disc.inDrive) stringResource(R.string.disc_in, disc.name) else disc.name) {
                                done(Native.changeDisc(handle, index))
                            }
                        }
                    }
                    atHand.side?.let { side ->
                        ToolButton2(stringResource(R.string.turn_disc, side)) {
                            val answer = Native.turnDisc(handle)
                            showDiscs = false
                            showPanel = false
                            val message =
                                if (answer.startsWith("ok:")) getString(R.string.side_up, answer.removePrefix("ok:")) else resources.reason(answer)
                            Toast.makeText(this@MainActivity, message, Toast.LENGTH_SHORT).show()
                        }
                    }
                    ToolButton2(stringResource(R.string.insert_another)) {
                        showDiscs = false
                        showInsertDialog = true
                    }
                }
            },
            dismissButton = {
                TextButton(onClick = { showDiscs = false }) { Text(stringResource(R.string.close)) }
            },
        )
    }

    override fun reset() {
        showPanel = false
        Native.reset(handle)
    }

    /**
     * Holds the screen in its remembered orientation, re-asserted on each resume: a locked
     * screen otherwise comes back in portrait, even though the phone has not turned.
     */
    private fun applyOrientation() {
        requestedOrientation = when (settings.orientation) {
            "landscape" -> ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
            "portrait" -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
            else -> ActivityInfo.SCREEN_ORIENTATION_USER
        }
    }

    override fun settings() {
        showPanel = false
        showSettings = true
    }

    override fun catalogues(shelf: Shelf) {
        catalogue = shelf
    }

    override fun open(found: Found) {
        this.found = found
    }

    override fun show(demos: List<Found>) {
        endShow()
        if (demos.isEmpty()) return
        val catalogues = Catalogues(games)
        // (the second time, from the library)
        val there = mutableMapOf<Found, Pair<String, About>>()
        val one = Show(
            demos,
            fetch = { found ->
                withContext(Dispatchers.IO) {
                    try {
                        there[found]?.let { (id, about) -> library.find(id)?.let { Ready(it.file, it.medium.readBytes(), about) } } ?: catalogues.file(found)
                    } catch (e: Exception) {
                        Log.w("bemu", "${found.entry.title}: $e")
                        null
                    }
                }
            },
            start = { found, ready ->
                // (not under what the user does)
                while (!resumed || busy || (if (home) overHome else covered)) delay(SHOW_STEP)
                tasks++
                val id = try {
                    withContext(worker.asCoroutineDispatcher()) {
                        val answer = start(ready.name, ready.bytes, ready.about, ofShow = show)
                        Log.i("bemu", "show ${ready.name}: $answer")
                        inside.takeIf { answer.startsWith("ok:") }
                    }
                } finally {
                    tasks--
                }
                id?.let { there[found] = it to ready.about }
                id != null
            },
            watch = {
                var seen = 0L
                while (!it.skipped && seen < settings.showMinutes * 60_000L) {
                    delay(SHOW_STEP)
                    if (resumed && !covered && film == null) seen += SHOW_STEP
                }
            },
        )
        show = one
        showing = lifecycleScope.launch {
            one.run()
            show = null
            Toast.makeText(this@MainActivity, R.string.show_nothing, Toast.LENGTH_LONG).show()
        }
    }

    /** No demo follows the one there is. */
    private fun endShow() {
        showing?.cancel()
        showing = null
        show = null
    }

    override fun nextDemo() {
        showPanel = false
        show?.skip()
    }

    override fun keepDemo() {
        showPanel = false
        endShow()
    }

    /**
     * A file a catalogue gave, given to the emulator (called off the main thread): the same answer as
     * [Native.load] ("ok:" and what autorun types, or "error:" and why).
     */
    private fun loadDownloaded(name: String, bytes: ByteArray, about: About): String {
        val answer = start(name, bytes, about)
        Log.i("bemu", "load $name: $answer")
        return answer
    }

    // a hardware keyboard and a gamepad

    // (before the views: the directions of a pad would move from button to button)
    override fun dispatchKeyEvent(event: KeyEvent): Boolean = physicalKey(event) || super.dispatchKeyEvent(event)

    override fun dispatchGenericMotionEvent(event: MotionEvent): Boolean {
        if (event.isFromSource(InputDevice.SOURCE_JOYSTICK) && event.action == MotionEvent.ACTION_MOVE) leftTrigger(event)
        if (!event.isFromSource(InputDevice.SOURCE_JOYSTICK) || event.action != MotionEvent.ACTION_MOVE || covered) {
            return super.dispatchGenericMotionEvent(event)
        }
        val bits = axisBits(
            event.getAxisValue(MotionEvent.AXIS_X),
            event.getAxisValue(MotionEvent.AXIS_Y),
            event.getAxisValue(MotionEvent.AXIS_HAT_X),
            event.getAxisValue(MotionEvent.AXIS_HAT_Y),
        )
        // (a stick at rest tells its place too: that is nobody playing)
        if (bits == 0 && pads.isNew(event.deviceId)) return true
        meet(event.deviceId)
        if (pads.stick(event.deviceId, bits)) played(event.deviceId)
        return true
    }

    /** L2 is a button on some gamepads, an axis on others (on both, the second says nothing new). */
    private fun leftTrigger(event: MotionEvent) {
        val down = maxOf(event.getAxisValue(MotionEvent.AXIS_LTRIGGER), event.getAxisValue(MotionEvent.AXIS_BRAKE)) > 0.5f
        if (down == triggerHeld) return
        triggerHeld = down
        if (!covered || rewindHeld != null) {
            gamepad = true
            holdRewind(down)
        }
    }

    private var triggerHeld = false

    /** What is held of the gamepads: their buttons and d-pads, their sticks and hats. */
    private val pads = Gamepads { InputDevice.getDevice(it) != null }
    private var fastHeld = false

    private fun physicalKey(event: KeyEvent): Boolean {
        val down = event.action == KeyEvent.ACTION_DOWN
        // (a television's remote control, a headset)
        if (event.keyCode == KeyEvent.KEYCODE_MEDIA_NEXT && show?.shown != null && !home) {
            if (down && event.repeatCount == 0) nextDemo()
            return true
        }
        // (a keyboard shares a bit with a gamepad: the whole source is asked for)
        val pad = event.isFromSource(InputDevice.SOURCE_GAMEPAD) || event.isFromSource(InputDevice.SOURCE_JOYSTICK)
        val action = if (pad) padAction(event.keyCode) else null
        if (action == PadAction.Panel) {
            if (down && event.repeatCount == 0 && !editing && !home && rewinding == null) showPanel = !showPanel
            return true
        }
        // (let go while the CPC goes back: that is what ends it)
        if (action == PadAction.Rewind && (!covered || rewindHeld != null)) {
            gamepad = true
            if (event.repeatCount == 0) holdRewind(down)
            return true
        }
        if (covered) return false
        val number = if (action == null) KEYS[event.keyCode] ?: return false else -1
        if (event.repeatCount > 0) return true
        if (action != null) gamepad = true
        when (action) {
            is PadAction.Joy -> {
                meet(event.deviceId)
                pads.button(event.deviceId, action.bit, down)
                played(event.deviceId)
            }
            is PadAction.Key -> Native.key(handle, action.number, down)
            PadAction.Fast -> {
                fastHeld = down
                runFast(down)
            }
            else -> Native.key(handle, number, down)
        }
        return true
    }

    companion object {
        /** Media bigger than this are refused (a DSK is a few hundred K). */
        const val MAX_FILE = 32 * 1024 * 1024
        /** The folder of the videos shared, and what says that the one in it was. */
        private const val VIDEOS = "videos"
        private const val GIVEN = "given"
        /** A video that ended longer ago than this, in milliseconds, is not proposed any more. */
        private const val AWAY = 3_600_000L
        /** A disc to insert is chosen among this many of the last programs, or from a file. */
        private const val MAX_RECENT = 8
        /** Between two steps of [Rewinding], while a gamepad's button goes back: four times as fast as time went. */
        private const val REWIND_STEP = 125L
        /** Between two looks at how long a demo was shown, in milliseconds. */
        private const val SHOW_STEP = 250L
        /** The instance state's key for [loading]. */
        private const val PENDING_LOAD = "pending_load"
        /** The instance state's keys for [program] and [home]. */
        private const val PROGRAM = "program"
        private const val HOME = "home"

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
    val words = LocalContext.current.resources
    var text by remember { mutableStateOf("") }
    LaunchedEffect(handle) {
        while (true) {
            val lines = Native.diagnostics(handle).lines()
            val speed = lines.firstOrNull { it.startsWith("Emulation:") }?.removePrefix("Emulation: ")
            val cpu = lines.firstOrNull { it.startsWith("CPU emulation:") }?.removePrefix("CPU emulation: ")
            text = if (speed == null) "" else words.report("$speed\n$cpu")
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
