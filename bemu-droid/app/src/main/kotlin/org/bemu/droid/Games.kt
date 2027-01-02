package org.bemu.droid

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.text.Normalizer

/**
 * A game bemu was tried with (games/list/games.json at the root of the repository; games/README.md),
 * and how it is played with the phone's controls: the keys it asks for, as buttons, and for one
 * that reads no joystick the keys the stick holds instead. The user's own choices for the program win.
 */
data class Game(
    val title: String,
    /** Its names, as [Games.plain] makes them. */
    val names: Set<String>,
    /**
     * The keys shown as buttons: what is written on each, and its number. Those the game asks for, then
     * those of the trainer of its disc ("infinite lives? Y/N").
     */
    val keys: List<Pair<String, Int>> = emptyList(),
    /** The key held for each bit of the joystick ([Joystick]); empty: the game reads the joystick. */
    val stick: Map<Int, Int> = emptyMap(),
    /** What its script and its picture are called. */
    val id: String = "",
    val by: String = "",
    val year: String = "",
    /** The addresses of its disc, or discs: it is not bemu's to give. */
    val files: List<String> = emptyList(),
) {
    /** A picture of it in bemu, made by its script (games/ID.csl) and kept with the sources. */
    val picture: String get() = "https://raw.githubusercontent.com/rgiot/bemu/master/games/pictures/$id.webp"

    val entry: Entry get() = Entry(id, title, by, "", year)

    val sheet: Sheet
        get() = Sheet(title, listOf(by).filter { it.isNotEmpty() }, year, "", emptyList(), "", picture, files.map { Link(it.substringAfterLast('/').substringAfterLast("?d="), it) })

    /** [layout] with this game's keys: in a row along the top, away from the thumbs and the picture's middle. */
    fun on(layout: ControlLayout, landscape: Boolean): ControlLayout {
        val more = keys.filter { (_, number) -> layout.keys.none { it.number == number } }
        return layout.copy(
            keys = layout.keys + more.mapIndexed { index, (label, number) ->
                // (landscape: down the left edge, above the stick; portrait: under the picture)
                // many of them: smaller, and closer
                val spot = when {
                    landscape && more.size > 6 -> Spot(0.04f + 0.07f * (index / 4), 0.07f + 0.115f * (index % 4), 0.78f)
                    landscape -> Spot(0.05f + 0.09f * (index / 3), 0.09f + 0.15f * (index % 3))
                    more.size > 10 -> Spot(0.07f + 0.123f * (index % 8), 0.45f + 0.06f * (index / 8), 0.8f)
                    else -> Spot(0.08f + 0.14f * (index % 5), 0.47f + 0.08f * (index / 5))
                }
                KeyButton(label, number, spot)
            },
        )
    }

    /** The keys held for the joystick's [bits]. */
    fun held(bits: Int): Set<Int> = stick.filterKeys { bits and it != 0 }.values.toSet()
}

/** The games known, by the name of the program. */
class Games(private val games: List<Game>) {
    private val byName = games.flatMap { game -> game.names.map { it to game } }.toMap()

    val all: List<Game> get() = games

    /** The game a program of this [title], or whose file is [file], is; null: none that is known. */
    fun find(title: String, file: String): Game? =
        listOf(title, title.substringBefore('('), file.substringBeforeLast('.'), file.substringBefore('('))
            .firstNotNullOfOrNull { byName[plain(it)] }

    /** The game [program] is; a demo has the name of none. */
    fun of(program: Program): Game? = if (program.game == false) null else find(program.title, program.file)

    /** Those with [text] in one of their names, or in who made them. */
    fun search(text: String): List<Game> {
        val plain = plain(text)
        return games.filter { game -> game.names.any { plain in it } || plain in plain(game.by) }
    }

    fun withId(id: String): Game? = games.find { it.id == id }

    companion object {
        /** The name of this list among the online catalogues ([Shelf]). */
        const val SOURCE = "bemu"

        /** What the joystick's bits are called in games.json. */
        private val CONTROLS = mapOf(
            "up" to Joystick.UP, "down" to Joystick.DOWN, "left" to Joystick.LEFT, "right" to Joystick.RIGHT,
            "fire" to Joystick.FIRE2, "fire2" to Joystick.FIRE1,
        )

        /** [name] without what may be written another way: case, accents, spaces, marks, a first or last article. */
        fun plain(name: String): String {
            val letters = Normalizer.normalize(name.lowercase(), Normalizer.Form.NFD).replace(Regex("\\p{M}+"), "").replace('_', ' ').trim()
            return letters.replace(Regex("^(the|la|le|el) |, (the|la|le|el)$"), "").replace("&", "and").replace(Regex("[^a-z0-9+]"), "")
        }

        fun parse(json: String): Games {
            val list = JSONObject(json).getJSONArray("games")
            return Games((0 until list.length()).map { read(list.getJSONObject(it)) })
        }

        private fun read(o: JSONObject): Game {
            val title = o.getString("title")
            val names = listOf(title) + o.optJSONArray("names").strings()
            val keys = (o.optJSONArray("keys").strings() + o.optJSONArray("trainer").strings()).distinct().sortedBy(::place).map { it to requireNotNull(numberOf(it)) { "$title: no key $it" } }
            val stick = o.optJSONObject("stick")
            return Game(
                title,
                names.map(::plain).toSet(),
                keys,
                stick?.keys()?.asSequence().orEmpty().associate { control ->
                    val key = stick!!.getString(control)
                    CONTROLS.getValue(control) to requireNotNull(numberOf(key)) { "$title: no key $key" }
                },
                o.getString("id"),
                o.optString("by"),
                o.optString("year"),
                o.optJSONArray("files").strings(),
            )
        }

        private fun JSONArray?.strings(): List<String> = if (this == null) emptyList() else (0 until length()).map { getString(it) }

        /** The answers first (yes in English or French, no), the digits in their order, then the others as they are listed. */
        private fun place(label: String): Int = when {
            label == "Y" || label == "O" -> 0
            label == "N" -> 1
            label.length == 1 && label[0].isDigit() -> 2 + label.toInt()
            else -> 12
        }

        /** The number of the key [label] says, as on the English keyboard. */
        private fun numberOf(label: String): Int? =
            ALL_KEYS.find { key -> key.label.replace('\n', ' ').equals(label, true) }?.number

        /** The app's list; none if it cannot be read. */
        fun load(context: Context): Games = try {
            context.assets.open("games.json").use { parse(it.readBytes().decodeToString()) }
        } catch (e: Exception) {
            android.util.Log.w("bemu", "games.json: $e")
            Games(emptyList())
        }
    }
}
