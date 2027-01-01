package org.bemu.droid

import android.content.res.Resources
import java.text.DecimalFormatSymbols
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.util.Locale

/*
 * What does not come from the strings of the app (the native side speaks English, the web sites
 * their own language), said in the app's language. What people wrote (titles, notes, names) and the
 * keys of the CPC stay as they are.
 */

/** A text of the app, with what goes in it. */
data class Said(val text: Int, val args: List<String> = emptyList())

fun Resources.say(said: Said): String = getString(said.text, *said.args.toTypedArray())

/** The language the app speaks, which is not always the phone's: dates and numbers follow it. */
fun Resources.spoken(): Locale = Locale.forLanguageTag(getString(R.string.language_tag))

/** The words of the forms and of the sheets of the catalogues, English or French, in lower case. */
private val WORDS: Map<String, Int> = mapOf(
    "type" to R.string.word_type, "year" to R.string.word_year, "language" to R.string.word_language,
    "order" to R.string.word_order, "title" to R.string.word_title, "newest" to R.string.word_newest,
    "last added to nvg" to R.string.word_last_added,
    "all" to R.string.word_all, "everything" to R.string.word_all, "all games" to R.string.word_all_games,
    "demo" to R.string.word_demo, "demos" to R.string.word_demo, "démo" to R.string.word_demo,
    "intro" to R.string.word_intro, "cracktro" to R.string.word_cracktro,
    "game" to R.string.word_game, "games" to R.string.word_game, "jeu" to R.string.word_game, "jeux" to R.string.word_game,
    "music" to R.string.word_music, "musique" to R.string.word_music,
    "graphics" to R.string.word_graphics, "graphisme" to R.string.word_graphics, "slideshow" to R.string.word_slideshow,
    "music disk" to R.string.word_music_disk, "musicdisk" to R.string.word_music_disk,
    "diskmag" to R.string.word_diskmag, "disk mag" to R.string.word_diskmag,
    "tool" to R.string.word_tool, "utility" to R.string.word_tool, "utilities" to R.string.word_tool, "utilitaire" to R.string.word_tool,
    "compilation" to R.string.word_compilation, "compilations" to R.string.word_compilation,
    "arcade" to R.string.word_arcade, "action" to R.string.word_action,
    "adventure" to R.string.word_adventure, "aventure" to R.string.word_adventure,
    "puzzle" to R.string.word_puzzle, "réflexion" to R.string.word_puzzle,
    "sports" to R.string.word_sports, "sport" to R.string.word_sports,
    "strategy" to R.string.word_strategy, "stratégie" to R.string.word_strategy,
    "board games" to R.string.word_board, "educational" to R.string.word_educational, "éducatif" to R.string.word_educational,
    "cartridges" to R.string.word_cartridges, "type-ins" to R.string.word_type_ins,
    "english" to R.string.word_english, "french" to R.string.word_french,
    "spanish" to R.string.word_spanish, "german" to R.string.word_german,
    "code" to R.string.word_code, "text" to R.string.word_text, "credits" to R.string.word_credits, "tags" to R.string.word_tags,
    "released at" to R.string.word_released_at, "also known as" to R.string.word_also_known,
)

private val SIZED_INTRO = Regex("""(\d+) ?(k|b|kb) intro""", RegexOption.IGNORE_CASE)
private val BYTES = Regex("""(\d+) bytes""", RegexOption.IGNORE_CASE)
private val KILOBYTES = Regex("""(\d+)k""", RegexOption.IGNORE_CASE)

/** [text] of a catalogue, if it is a word of the app. */
fun wordOf(text: String): Said? {
    val word = text.trim().lowercase(Locale.ROOT)
    WORDS[word]?.let { return Said(it) }
    SIZED_INTRO.matchEntire(word)?.let { (_, size, unit) ->
        return Said(if (unit == "b") R.string.word_intro_bytes else R.string.word_intro_kilobytes, listOf(size))
    }
    BYTES.matchEntire(word)?.let { return Said(R.string.word_bytes, listOf(it.groupValues[1])) }
    KILOBYTES.matchEntire(word)?.let { return Said(R.string.word_kilobytes, listOf(it.groupValues[1])) }
    return null
}

private operator fun MatchResult.component1() = value
private operator fun MatchResult.component2() = groupValues[1]
private operator fun MatchResult.component3() = groupValues[2]

fun Resources.word(text: String): String = wordOf(text)?.let(::say) ?: text

/** What a production is ("Demo, 64K Intro", "DEMO -> Graphisme"): the words known, else the site's. */
fun Resources.kind(text: String): String =
    text.split("->", ">", ",", "/").mapNotNull { part -> wordOf(part)?.let(::say) }.distinct().joinToString(", ").ifEmpty { text }

/** A date of a catalogue: a whole one as the language writes it, a year as it is. */
fun Resources.date(text: String): String = try {
    LocalDate.parse(text).format(DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withLocale(spoken()))
} catch (e: java.time.DateTimeException) {
    text
}

private val HEADING = Regex("""(^|; )([A-Z][a-z]+(?: [a-z]+)*): """, RegexOption.MULTILINE)
private val DOWNLOADS = Regex("""^(\d+) downloads$""", RegexOption.MULTILINE)
private val UNREAD_DOWNLOADS = Regex("""\(the downloads could not be read: .*\)""")

/** The notes of a sheet: what their authors wrote, under headings in the app's language. */
fun Resources.notes(text: String): String = text
    .replace(HEADING) { found ->
        val (_, before, heading) = found
        wordOf(heading)?.let { before + getString(R.string.field_value, say(it), "") } ?: found.value
    }
    .replace(DOWNLOADS) { getString(R.string.downloads, it.groupValues[1]) }
    .replace(UNREAD_DOWNLOADS) { getString(R.string.failed_downloads) }

/** Why something failed: what the native side or Android says, and what the user is told. */
private val REASONS: List<Pair<Regex, Int>> = listOf(
    "refused the API key" to R.string.key_refused,
    "^needs-key:" to R.string.key_needed,
    "^challenge:" to R.string.failed_challenge,
    "Dns Failed|Connection Failed|Network Error|Proxy failed|timed out" to R.string.failed_network,
    """HTTP (\d{3})""" to R.string.failed_site,
    "unexpected answer|bad JSON|answered|search failed|redirect" to R.string.failed_answer,
    "no such production|no sheet for|not in the last searches" to R.string.failed_gone,
    "unreadable or too big|more than \\d+ MB" to R.string.failed_too_big,
    "no disc in this archive" to R.string.failed_no_disc,
    "nothing to open in this archive" to R.string.failed_archive,
    "only a disc goes in the drive" to R.string.failed_not_disc,
    "is a web page, not a file" to R.string.failed_web_page,
    "not a disc, a cartridge" to R.string.failed_unknown_file,
    "CSL scripts" to R.string.failed_script,
    "only YM songs" to R.string.failed_song,
    "no disc to turn over" to R.string.failed_turn,
    "none of its groups chosen" to R.string.failed_choice,
    "no emulator|emulator stopped|: closed" to R.string.failed_emulator,
    "nothing saved here|saved cannot be read|does not start from its medium" to R.string.not_restored,
).map { (said, text) -> Regex(said) to text }

/** What is told for [error]; the app's log has the error itself. */
fun reasonOf(error: String): Said {
    val (said, text) = REASONS.firstOrNull { it.first.containsMatchIn(error) } ?: return Said(R.string.failed)
    return Said(text, said.find(error)!!.groupValues.drop(1))
}

fun Resources.reason(error: String): String {
    android.util.Log.w("bemu", "told the user of: $error")
    return say(reasonOf(error))
}

/** What the measurements of the native side are made of; `R.array.report` has them in the app's language. */
val REPORT = listOf(
    "Draw submission is CPU time, not GPU execution time.", "Collecting measurements...", "Updating measurements...",
    "Emulator unavailable", "Diagnostics unavailable", "surface unavailable", "CRT compute available: true",
    "CRT compute available: false", "Last picture:", "not drawn yet", "Draw on its thread:", "Display requested:",
    "frame skipping:", "Draw attempts:", "CPU emulation:", "Draw submission:", "Pacing wait:", "Emulation:", "Graphics:",
    "Surface:", "Sound:", "requested, unavailable", "on (buffer", ": off", "frames/s", "ms/picture", "ms/frame", "ms/attempt",
    "% of 50.08 Hz",
)

/** [report] of the native side with [words] in place of [REPORT]'s, and the decimal [point] of the language. */
fun translated(report: String, words: List<String>, point: Char): String =
    REPORT.zip(words).fold(report) { text, (said, word) -> text.replace(said, word) }
        .replace(Regex("""(\d)\.(\d+)(?= ?(?:ms|Hz|/s|images|frames))""")) { it.groupValues[1] + point + it.groupValues[2] }

fun Resources.report(text: String): String =
    translated(text, getStringArray(R.array.report).toList(), DecimalFormatSymbols.getInstance(spoken()).decimalSeparator)

private val CARTRIDGE = Regex("""\(cartridge, (\d+)K\)$""")

/** A group of a CRO, to choose: "Game (cartridge, 128K)". */
fun Resources.group(text: String): String = text
    .replace(CARTRIDGE) { getString(R.string.group_cartridge, it.groupValues[1]) }
    .replace("(ROMs: ", "(" + getString(R.string.field_value, "ROM", ""))

/** What a key of the screen has on it: the CPC's own legends, but for the space bar, which has none. */
fun Resources.keyName(label: String): String = if (label == "SPACE") getString(R.string.key_space) else label
