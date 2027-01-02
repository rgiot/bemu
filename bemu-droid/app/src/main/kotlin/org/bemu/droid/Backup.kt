package org.bemu.droid

import org.json.JSONObject
import java.io.ByteArrayOutputStream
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

    /** It failed, some programs being in the library already. */
    class Partly(cause: Exception) : IOException(cause)

    /** Written in [out]; how many programs it holds (not those damaged). [room]: a folder for it meanwhile. */
    fun write(library: Library, settings: Settings, out: OutputStream, room: File): Int {
        val programs = library.programs().filter { library.isWhole(it.folder) }
        val zip = ZipOutputStream(out.buffered())
        zip.putNextEntry(ZipEntry(HEAD))
        zip.write(JSONObject().put("version", VERSION).put("programs", programs.size).put("settings", settings.toPrefsJson()).toString().toByteArray())
        for (program in programs) {
            // (copied first: saving it again does not wait for where this is written)
            val copy = File(room, program.id)
            try {
                copy.deleteRecursively()
                synchronized(library.saves) { copy(program.folder, copy) }
                if (!library.isWhole(copy)) throw IOException("${program.title} is gone")
                for (file in copy.walkTopDown().filter { it.isFile }.sorted()) {
                    val name = "${program.id}/${file.relativeTo(copy).invariantSeparatorsPath}"
                    zip.putNextEntry(ZipEntry(name).setLastModifiedTime(FileTime.fromMillis(file.lastModified())))
                    file.inputStream().use { it.copyTo(zip) }
                }
            } finally {
                room.deleteRecursively()
            }
        }
        zip.finish()
        zip.flush()
        return programs.size
    }

    /** The files of the program in [folder], each as old as it is. */
    private fun copy(folder: File, to: File) {
        for (file in folder.walkTopDown().filter { it.isFile }) {
            val path = file.relativeTo(folder).invariantSeparatorsPath
            if (!NAME.matches("${folder.name}/$path")) continue
            val copy = File(to, path)
            copy.parentFile?.mkdirs()
            file.copyTo(copy)
            copy.setLastModified(file.lastModified())
        }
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
            val head = JSONObject(ByteArrayOutputStream().also { copyAtMost(zip, it, SMALL) }.toString("UTF-8"))
            if (head.getInt("version") > VERSION) throw IOException("the backup of a more recent bemu")
            // (the phone is not to be filled)
            room.mkdirs()
            var left = room.usableSpace - FREE
            while (true) {
                val entry = zip.nextEntry ?: break
                // (names of a file from anywhere: only those this writes)
                if (!NAME.matches(entry.name)) continue
                val file = File(room, entry.name)
                file.parentFile?.mkdirs()
                val most = when {
                    file.name == "medium" -> MainActivity.MAX_FILE.toLong()
                    file.extension == "json" -> SMALL
                    else -> BIG
                }
                file.outputStream().use { left -= copyAtMost(zip, it, minOf(most, left)) }
                entry.lastModifiedTime?.let { file.setLastModified(it.toMillis()) }
            }
            val folders = room.listFiles().orEmpty().filter(library::isWhole)
            if (folders.size != head.getInt("programs")) throw IOException("the backup is not whole")
            try {
                folders.forEach(library::merge)
            } catch (e: Exception) {
                throw Partly(e)
            }
            return Brought(folders.size, Settings.fromPrefsJson(head.getString("settings")))
        } finally {
            room.deleteRecursively()
        }
    }

    /** What is left of [input] written in [out]: refused beyond [most] bytes, as a small zip can hold a huge file. */
    private fun copyAtMost(input: InputStream, out: OutputStream, most: Long): Long {
        val buffer = ByteArray(64 * 1024)
        var size = 0L
        while (true) {
            val read = input.read(buffer)
            if (read < 0) return size
            size += read
            if (size > most) throw IOException("too big")
            out.write(buffer, 0, read)
        }
    }

    /** The most a file holds, in bytes: a description; a disc or a snapshot. */
    private const val SMALL = 1L shl 20
    private const val BIG = 128L shl 20

    /** What is left free on the phone. */
    private const val FREE = 64L shl 20

    private const val HEAD = "bemu.json"
    private const val VERSION = 1

    /** The files of a program: see [Program], and the emulator's `save_state`. */
    private val NAME = Regex("""[0-9a-f]{32}/(?:medium|meta\.json|(?:auto|slot[1-${Program.SLOTS}])/[A-Za-z0-9_-]+(?:\.[A-Za-z0-9]+)?)""")
}
