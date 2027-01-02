package org.bemu.droid

import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.nio.file.attribute.FileTime
import java.util.zip.ZipEntry
import java.util.zip.ZipInputStream
import java.util.zip.ZipOutputStream

/**
 * The library and the settings in one file, a zip, for another phone: [HEAD], which says how many programs
 * follow, then each program's folder as the [Library] has it. Slow: not for the main thread.
 */
object Backup {
    /** What a file brought: the programs it held, and the settings (null: unreadable). */
    class Brought(val programs: Int, val settings: Settings?)

    /** Written in [out]; how many programs it holds. */
    fun write(library: Library, settings: Settings, out: OutputStream): Int {
        val programs = library.programs()
        val zip = ZipOutputStream(out.buffered())
        zip.putNextEntry(ZipEntry(HEAD))
        zip.write(JSONObject().put("version", VERSION).put("programs", programs.size).put("settings", settings.toPrefsJson()).toString().toByteArray())
        for (program in programs) {
            for (file in program.folder.walkTopDown().filter { it.isFile }.sorted()) {
                val name = "${program.id}/${file.relativeTo(program.folder).invariantSeparatorsPath}"
                if (!NAME.matches(name)) continue
                zip.putNextEntry(ZipEntry(name).setLastModifiedTime(FileTime.fromMillis(file.lastModified())))
                file.inputStream().use { it.copyTo(zip) }
            }
        }
        zip.finish()
        zip.flush()
        return programs.size
    }

    /**
     * What [input] holds, added to [library]: of a program that both have, the more recent of each save
     * (see [Library.merge]). Nothing is added of a file that is not whole. [room]: a folder for it
     * meanwhile, on the same disk as the library.
     */
    fun read(input: InputStream, library: Library, room: File): Brought {
        room.deleteRecursively()
        try {
            val zip = ZipInputStream(input.buffered())
            if (zip.nextEntry?.name != HEAD) throw IOException("not a backup of bemu")
            val head = JSONObject(zip.readBytes().decodeToString())
            if (head.getInt("version") > VERSION) throw IOException("the backup of a more recent bemu")
            while (true) {
                val entry = zip.nextEntry ?: break
                // (names of a file from anywhere: only those this writes)
                if (!NAME.matches(entry.name)) continue
                val file = File(room, entry.name)
                file.parentFile?.mkdirs()
                file.outputStream().use { zip.copyTo(it) }
                entry.lastModifiedTime?.let { file.setLastModified(it.toMillis()) }
            }
            val folders = room.listFiles().orEmpty().filter(library::isWhole)
            if (folders.size != head.getInt("programs")) throw IOException("the backup is not whole")
            folders.forEach(library::merge)
            return Brought(folders.size, Settings.fromPrefsJson(head.getString("settings")))
        } finally {
            room.deleteRecursively()
        }
    }

    private const val HEAD = "bemu.json"
    private const val VERSION = 1

    /** The files of a program: see [Program], and the emulator's `save_state`. */
    private val NAME = Regex("""[0-9a-f]{32}/(?:medium|meta\.json|(?:auto|slot[1-${Program.SLOTS}])/[A-Za-z0-9_-]+(?:\.[A-Za-z0-9]+)?)""")
}
