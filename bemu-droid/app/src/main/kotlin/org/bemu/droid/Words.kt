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
    // NVG's genres, and what it says of a file
    "platform game" to R.string.word_platform,
    "arcade game" to R.string.word_arcade_game,
    "other game" to R.string.word_other_game,
    "puzzle game" to R.string.word_puzzle_game,
    "board game" to R.string.word_board_game,
    "strategy game" to R.string.word_strategy_game,
    "sports game" to R.string.word_sports_game,
    "sport game" to R.string.word_sports_game,
    "educational game" to R.string.word_educational_game,
    "simulation game" to R.string.word_simulation,
    "simulation" to R.string.word_simulation,
    "cartridge game" to R.string.word_cartridge_game,
    "type-in game" to R.string.word_type_in_game,
    "type-in" to R.string.word_type_in_game,
    "text adventure" to R.string.word_text_adventure,
    "text adventure game" to R.string.word_text_adventure,
    "text adventure with graphics" to R.string.word_text_adventure_pictures,
    "graphic adventure" to R.string.word_graphic_adventure,
    "graphic adventure game" to R.string.word_graphic_adventure,
    "arcade adventure" to R.string.word_arcade_adventure,
    "space shoot-'em-up" to R.string.word_space_shooter,
    "plane shoot-'em-up" to R.string.word_plane_shooter,
    "3d space shoot-'em-up" to R.string.word_space_shooter_3d,
    "shoot-'em-up" to R.string.word_shooter,
    "beat-'em-up" to R.string.word_beat_em_up,
    "target shooting" to R.string.word_target_shooting,
    "maze exploration" to R.string.word_maze,
    "exploration" to R.string.word_exploration,
    "quiz game" to R.string.word_quiz,
    "role-playing game" to R.string.word_role_playing,
    "business simulation" to R.string.word_business,
    "ball game" to R.string.word_ball,
    "car racing" to R.string.word_car_racing,
    "football" to R.string.word_football,
    "football management" to R.string.word_football_management,
    "miscellaneous games" to R.string.word_misc_games,
    "games compilation" to R.string.word_misc_games,
    "map" to R.string.word_map,
    "music composer" to R.string.word_music_composer,
    "disc utility" to R.string.word_disc_utility,
    "art package" to R.string.word_art_package,
    "other program" to R.string.word_other_program,
    "documentation" to R.string.word_documentation,
    "emulator" to R.string.word_emulator,
    "amstrad cpc emulator" to R.string.word_cpc_emulator,
    "windows utility" to R.string.word_windows_utility,
    "ms-dos utility" to R.string.word_dos_utility,
    "cheats" to R.string.word_cheats,
    "comic strip" to R.string.word_comic,
    "cartridge" to R.string.word_cartridge,
    "italian" to R.string.word_italian,
    "greek" to R.string.word_greek,
    "portuguese" to R.string.word_portuguese,
    "dutch" to R.string.word_dutch,
    "catalan" to R.string.word_catalan,
    "starts with" to R.string.word_starts_with,
    "memory" to R.string.word_memory,
    "problems" to R.string.word_problems,
    "requires basic 1.1" to R.string.word_basic_11,
    "basic 1.1 only" to R.string.word_basic_11,
    "128k only" to R.string.word_only_128k,
    "only works on cp/m plus" to R.string.word_only_cpm,
    "games can only be saved to cassette" to R.string.word_saves_on_tape,
    "doesn't load on cpc464 machines" to R.string.word_not_464,
    "doesn't work on cpc464 machines" to R.string.word_not_464,
    "doesn't load on cpc664 machines" to R.string.word_not_664,
    "doesn't work on cpc664 machines" to R.string.word_not_664,
    "doesn't load on cpc464 and cpc664 machines" to R.string.word_not_464_664,
    "doesn't work on cpc464 and cpc664 machines" to R.string.word_not_464_664,
    "only works on plus machines" to R.string.word_only_plus,
    "doesn't load on plus machines" to R.string.word_not_plus,
    "doesn't work on plus machines" to R.string.word_not_plus,
    "title screen is defaced" to R.string.word_title_defaced,
    "doesn't work on some emulators" to R.string.word_not_emulators,
    "doesn't load on some emulators" to R.string.word_not_emulators,
    "can't save games to disc" to R.string.word_no_disc_saves,
    "games can't be saved to disc" to R.string.word_no_disc_saves,
    "only works on cpc464 machines" to R.string.word_only_464,
    "cpc464 only" to R.string.word_only_464,
    "cpc6128 only" to R.string.word_only_6128,
    "released at" to R.string.word_released_at, "also known as" to R.string.word_also_known,
)

private val SIZED_INTRO = Regex("""(\d+) ?(k|b|kb) intro""", RegexOption.IGNORE_CASE)
private val BYTES = Regex("""(\d+) bytes""", RegexOption.IGNORE_CASE)
private val KILOBYTES = Regex("""(\d+)k""", RegexOption.IGNORE_CASE)

/** A genre of NVG told in more words ("Motorbike racing", "3D shoot-'em-up"): what it ends with. */
private val ENDINGS = listOf(
    "shoot-'em-up" to R.string.word_shooter,
    "beat-'em-up" to R.string.word_beat_em_up,
    "maze exploration" to R.string.word_maze,
    "platform game" to R.string.word_platform,
    "racing" to R.string.word_racing,
    "driving game" to R.string.word_racing,
    "strategy game" to R.string.word_strategy_game,
    "war game" to R.string.word_strategy_game,
    "adventure" to R.string.word_adventure,
    "with icons" to R.string.word_graphic_adventure,
    "with graphics/icons" to R.string.word_text_adventure_pictures,
    "adv. with graphics" to R.string.word_text_adventure_pictures,
    "exploration" to R.string.word_exploration,
    "investigation" to R.string.word_adventure,
    "simulation" to R.string.word_simulation,
    "simulator" to R.string.word_simulation,
    "management" to R.string.word_management,
    "tutor" to R.string.word_educational_game,
    "quiz" to R.string.word_quiz,
    "hangman" to R.string.word_puzzle_game,
    "chess" to R.string.word_chess,
    "card game" to R.string.word_card_game,
    "poker" to R.string.word_card_game,
    "fruit machine" to R.string.word_fruit_machine,
    "pinball" to R.string.word_pinball,
    "snake game" to R.string.word_snake,
    "fighting" to R.string.word_beat_em_up,
    "karate" to R.string.word_karate,
    "boxing" to R.string.word_boxing,
    "tennis" to R.string.word_tennis,
    "golf" to R.string.word_golf,
    "cricket" to R.string.word_cricket,
    "athletics" to R.string.word_athletics,
    "word processor" to R.string.word_word_processor,
    "database" to R.string.word_database,
    "spreadsheet" to R.string.word_spreadsheet,
    "assembler" to R.string.word_assembler,
    "copier" to R.string.word_disc_utility,
    "compressor" to R.string.word_tool,
    "toolkit" to R.string.word_tool,
    "package" to R.string.word_tool,
    "utility" to R.string.word_tool,
    "converter" to R.string.word_tool,
    "editor" to R.string.word_editor,
    "creator" to R.string.word_editor,
    "designer" to R.string.word_editor,
    "inlay" to R.string.word_inlay,
    "game" to R.string.word_game,
    "games" to R.string.word_misc_games,
    "programs" to R.string.word_other_program,
    "program" to R.string.word_other_program,
)

private val CLONE = Regex("""(.+) clone""")
private val WITH_TOOL = Regex("""(.+) \([^)]*\)""")

/** [text] of a catalogue, if it is a word of the app. */
fun wordOf(text: String): Said? {
    val word = text.trim().lowercase(Locale.ROOT)
    WORDS[word]?.let { return Said(it) }
    SIZED_INTRO.matchEntire(word)?.let { (_, size, unit) ->
        return Said(if (unit == "b") R.string.word_intro_bytes else R.string.word_intro_kilobytes, listOf(size))
    }
    BYTES.matchEntire(word)?.let { return Said(R.string.word_bytes, listOf(it.groupValues[1])) }
    KILOBYTES.matchEntire(word)?.let { return Said(R.string.word_kilobytes, listOf(it.groupValues[1])) }
    // "Pac-Man clone", "Text adventure (PAW)": the name stays
    CLONE.matchEntire(text.trim())?.let { return Said(R.string.word_clone, listOf(it.groupValues[1])) }
    WITH_TOOL.matchEntire(word)?.let { found -> return WORDS[found.groupValues[1]]?.let { Said(it) } }
    return null
}

private operator fun MatchResult.component1() = value
private operator fun MatchResult.component2() = groupValues[1]
private operator fun MatchResult.component3() = groupValues[2]

fun Resources.word(text: String): String = wordOf(text)?.let(::say) ?: text

private fun genreOf(text: String): Said? {
    val name = text.trim().lowercase(Locale.ROOT).substringBefore(" (")
    return wordOf(text) ?: ENDINGS.firstOrNull { (end, _) -> name == end || name.endsWith(" $end") }?.let { Said(it.second) }
}

/** What a production is ("Demo, 64K Intro", "DEMO -> Graphisme"): the words known, else the site's. */
fun Resources.kind(text: String): String = genres(text).map(::say).distinct().joinToString(", ").ifEmpty { text }

/** The genres of [text]: whole, else each of its parts ("Platform game/shoot-'em-up"). */
fun genres(text: String): List<Said> =
    genreOf(text)?.let(::listOf) ?: text.split("->", ">", ",", "/").mapNotNull(::genreOf)

/** A date of a catalogue: a whole one as the language writes it, a year as it is. */
fun Resources.date(text: String): String = try {
    LocalDate.parse(text).format(DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withLocale(spoken()))
} catch (e: java.time.DateTimeException) {
    text
}

private val HEADING = Regex("""(^|; )([A-Z][a-z]+(?: [a-z]+)*): """, RegexOption.MULTILINE)
/** The lines whose value is made of words of the app too: "Language: English, French". */
private val LISTED = Regex("""^(Language|Problems): (.*)$""", RegexOption.MULTILINE)
private val DOWNLOADS = Regex("""^(\d+) downloads$""", RegexOption.MULTILINE)
private val UNREAD_DOWNLOADS = Regex("""\(the downloads could not be read: .*\)""")

/** The notes of a sheet: what their authors wrote, under headings in the app's language. */
fun Resources.notes(text: String): String = text
    .replace(LISTED) { found ->
        val (_, heading, value) = found
        val separator = if (heading == "Language") ", " else "; "
        "$heading: " + value.split(separator).joinToString(separator, transform = ::word)
    }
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
    "nothing could be read in the index|a page, not the index|unexpected answer|bad JSON|answered|search failed|redirect" to R.string.failed_answer,
    "no such production|no sheet for|not in the last searches|not in the index" to R.string.failed_gone,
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
    "% of 50.08 Hz", "Rewind:",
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
