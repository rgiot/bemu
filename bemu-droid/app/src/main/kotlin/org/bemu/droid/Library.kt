package org.bemu.droid

import org.json.JSONObject
import java.io.File
import java.io.InputStream
import java.security.MessageDigest

/**
 * A program of the [Library]: a folder with the file as it was given, what is said of it
 * (meta.json) and its machines saved, the one left last ([auto]) and the user's ([slot]).
 */
data class Program(
    val folder: File,
    /** The name of its file, which tells the emulator what it is. */
    val file: String,
    val title: String,
    /** When it was last opened. */
    val played: Long,
    val favourite: Boolean = false,
    /** The joystick on the screen, as chosen for this program; null: as the settings say. */
    val joystick: Boolean? = null,
    /** The touch controls as placed for this program, the phone held either way; null: see [Game.on]. */
    val landscape: ControlLayout? = null,
    val portrait: ControlLayout? = null,
    /** The model it is made for (see [modelFor]); null: as the settings say. */
    val model: String? = null,
    /** The machine the user chose for this program; null: see [Settings.on]. */
    val machine: Machine? = null,
    /** A game (true) or a demo, as its catalogue says; null: not known. */
    val game: Boolean? = null,
) {
    val id: String get() = folder.name

    /** The file as it was given: what the CPC writes on a disc is in the machines saved. */
    val medium: File get() = File(folder, "medium")

    /** The machine as it was left. */
    val auto: File get() = File(folder, "auto")

    fun slot(number: Int) = File(folder, "slot$number")

    companion object {
        const val SLOTS = 4

        /** Whether a machine is saved in [folder] (its last file written, see the emulator's `save_state`). */
        fun saved(folder: File) = File(folder, "state.json").isFile

        fun savedAt(folder: File) = File(folder, "state.json").lastModified()

        /** What the machine saved in [folder] showed. */
        fun picture(folder: File) = File(folder, "picture.png")
    }
}

/** Some of the programs of the library: [has], of one and whether it is a game (null: not known). */
enum class Kind(val label: Int, val has: (Program, Boolean?) -> Boolean) {
    ALL(R.string.word_all, { _, _ -> true }),
    FAVOURITES(R.string.favourites, { program, _ -> program.favourite }),
    GAMES(R.string.games, { _, game -> game == true }),
    DEMOS(R.string.demos, { _, game -> game == false });

    companion object {
        /** Those worth a choice among [programs]: some have it, and not all. */
        fun of(programs: List<Program>, game: (Program) -> Boolean?): List<Kind> {
            val some = entries.filter { kind -> kind != ALL && programs.count { kind.has(it, game(it)) } in 1 until programs.size }
            return if (some.isEmpty()) some else listOf(ALL) + some
        }
    }
}

/** What a catalogue says of a program: its [title], whether it is [watched] (a demo) rather than played, and the [model] it is for. */
data class About(val title: String, val watched: Boolean, val model: String? = null)

/** The model for a production of these [platforms]: a CPC+ if it is one of them, as it may show more there; null: any. */
fun modelFor(platforms: List<String>): String? =
    "6128plus".takeIf { platforms.any { it.startsWith("Amstrad", true) && it.endsWith("Plus", true) } }

/**
 * The programs the user opened, each once (by what its file holds, whatever its name), in
 * folders of [root]. Called from several threads.
 */
class Library(private val root: File) {
    /** Held while a machine is saved in a program's folder, and while one is copied. */
    val saves = Any()

    /** The last opened first. */
    @Synchronized
    fun programs(): List<Program> =
        root.listFiles().orEmpty().mapNotNull(::read).sortedByDescending { it.played }

    @Synchronized
    fun find(id: String): Program? = read(File(root, id))

    /** The program whose file is [bytes], if it was opened before. */
    @Synchronized
    fun holding(bytes: ByteArray): Program? = read(folderOf(bytes))

    private fun folderOf(bytes: ByteArray): File = folderOf(bytes.inputStream())

    private fun folderOf(bytes: InputStream): File {
        val digest = MessageDigest.getInstance("SHA-256")
        val buffer = ByteArray(64 * 1024)
        while (true) digest.update(buffer, 0, bytes.read(buffer).takeIf { it > 0 } ?: break)
        return File(root, digest.digest().take(16).joinToString("") { "%02x".format(it) })
    }

    /**
     * The program of the file [name], put in the library if it is not there; opened [now]. [about]:
     * what the catalogue it comes from says of it.
     */
    @Synchronized
    fun add(name: String, bytes: ByteArray, now: Long = System.currentTimeMillis(), about: About? = null): Program {
        // a name from another app: never a path
        val file = name.substringAfterLast('/').substringAfterLast('\\').ifBlank { "file" }
        val folder = folderOf(bytes)
        read(folder)?.let { return write(it.copy(played = now, model = about?.model ?: it.model, game = about?.let { a -> !a.watched } ?: it.game)) }
        folder.mkdirs()
        val program = Program(
            folder, file, about?.title?.ifBlank { null } ?: titleOf(file), now,
            joystick = false.takeIf { about?.watched == true }, model = about?.model, game = about?.let { !it.watched },
        )
        whole(program.medium) { it.writeBytes(bytes) }
        return write(program)
    }

    @Synchronized
    fun favourite(program: Program, favourite: Boolean) {
        read(program.folder)?.let { write(it.copy(favourite = favourite)) }
    }

    @Synchronized
    fun joystick(program: Program, joystick: Boolean): Program? =
        read(program.folder)?.let { write(it.copy(joystick = joystick)) }

    /** [program] is called [title]; the name of its file again if it is blank. */
    @Synchronized
    fun rename(program: Program, title: String) {
        read(program.folder)?.let { write(it.copy(title = title.trim().ifEmpty { titleOf(it.file) })) }
    }

    /** The machine the user chose for [program]. */
    @Synchronized
    fun machine(program: Program, machine: Machine): Program? =
        read(program.folder)?.let { write(it.copy(machine = machine)) }

    /** The touch controls placed for [program] alone. */
    @Synchronized
    fun placed(program: Program, landscape: ControlLayout?, portrait: ControlLayout?): Program? =
        read(program.folder)?.let { write(it.copy(landscape = landscape, portrait = portrait)) }

    @Synchronized
    fun opened(program: Program, now: Long = System.currentTimeMillis()) {
        read(program.folder)?.let { write(it.copy(played = now)) }
    }

    @Synchronized
    fun remove(program: Program) {
        program.folder.deleteRecursively()
    }

    /** Whether [folder] holds a program, and the file it is named after. */
    fun isWhole(folder: File): Boolean = read(folder)?.let { it.medium.inputStream().use(::folderOf).name == folder.name } == true

    /**
     * The program of [folder], from another phone, moved in the library. If it is there already: the more
     * recent of each of its saves, and what was said of it by the one opened last.
     */
    @Synchronized
    fun merge(folder: File) {
        val theirs = read(folder) ?: return
        val to = File(root, folder.name)
        val mine = read(to)
        if (mine == null) {
            root.mkdirs()
            to.deleteRecursively()
            check(folder.renameTo(to)) { "${theirs.file} cannot be moved" }
            return
        }
        for (new in listOf(theirs.auto) + (1..Program.SLOTS).map(theirs::slot)) {
            val old = File(to, new.name)
            if (!Program.saved(new) || Program.saved(old) && Program.savedAt(old) >= Program.savedAt(new)) continue
            val aside = File(to, "${new.name}.old")
            aside.deleteRecursively()
            old.renameTo(aside)
            if (!new.renameTo(old)) {
                aside.renameTo(old)
                error("${theirs.file} cannot be moved")
            }
            aside.deleteRecursively()
        }
        val last = if (theirs.played > mine.played) theirs.copy(folder = to) else mine
        write(last.copy(favourite = mine.favourite || theirs.favourite))
    }

    /** The files of [recent], what the versions before kept, become programs; the folder goes. */
    @Synchronized
    fun migrate(recent: File) {
        val files = recent.listFiles() ?: return
        for (file in files.filter { it.isFile }) {
            val bytes = file.readBytes()
            add(file.name, bytes, file.lastModified())
            file.delete()
        }
        recent.deleteRecursively()
    }

    private fun read(folder: File): Program? = try {
        val o = JSONObject(File(folder, META).readText())
        val file = o.getString("file")
        val joystick = if (o.has("joystick")) o.getBoolean("joystick") else null
        fun layout(name: String, default: ControlLayout) = o.optJSONObject(name)?.let { ControlLayout.fromJson(it, default) }
        Program(
            folder, file, o.optString("title", titleOf(file)), o.optLong("played"), o.optBoolean("favourite"), joystick,
            layout("landscape", ControlLayout.LANDSCAPE), layout("portrait", ControlLayout.PORTRAIT),
            o.optString("model").takeIf { it in Settings.MODELS },
            o.optJSONObject("machine")?.let { m ->
                Machine(m.getString("model"), m.getString("crtc"), m.getString("ram"))
                    .takeIf { it.model in Settings.MODELS && it.crtc in Settings.CRTCS && it.ram in Settings.RAMS }
            },
            if (o.has("game")) o.getBoolean("game") else null,
        )
            .takeIf { it.medium.isFile }
    } catch (e: Exception) {
        null
    }

    private fun write(program: Program): Program {
        val meta = JSONObject()
            .put("file", program.file)
            .put("title", program.title)
            .put("played", program.played)
            .put("favourite", program.favourite)
            .putOpt("joystick", program.joystick)
            .putOpt("landscape", program.landscape?.toJson())
            .putOpt("portrait", program.portrait?.toJson())
            .putOpt("model", program.model)
            .putOpt("game", program.game)
            .putOpt("machine", program.machine?.let { JSONObject().put("model", it.model).put("crtc", it.crtc).put("ram", it.ram) })
        whole(File(program.folder, META)) { it.writeText(meta.toString()) }
        return program
    }

    /** [file] written whole or not at all. */
    private fun whole(file: File, write: (File) -> Unit) {
        val part = File(file.path + ".part")
        write(part)
        check(part.renameTo(file)) { "${file.name} cannot be written" }
    }

    companion object {
        private const val META = "meta.json"

        fun titleOf(file: String): String =
            file.substringBeforeLast('.').replace('_', ' ').trim().ifEmpty { file }

        /** The programs whose title has every word of [text], the favourites first. */
        fun search(programs: List<Program>, text: String): List<Program> {
            val words = text.split(' ').filter { it.isNotBlank() }
            return programs.filter { p -> words.all { p.title.contains(it, ignoreCase = true) } }
                .sortedByDescending { it.favourite }
        }
    }
}
