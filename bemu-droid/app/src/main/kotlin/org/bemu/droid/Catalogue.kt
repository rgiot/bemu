package org.bemu.droid

import org.json.JSONArray
import org.json.JSONObject

/** What is looked for online, and where: names of the native side (see [Native.catalogueFields]), the best first. */
enum class Shelf(val label: Int, val sources: List<Pair<String, String>>) {
    DEMOS(R.string.demos, listOf("demozoo" to "Demozoo", "pouet" to "Pouet")),
    GAMES(R.string.games, listOf(Games.SOURCE to "bemu", "nvg" to "NVG", "rulez" to "CPCRulez", "power" to "CPC Power")),
}

/** The Demozoo API key is asked for when the error starts with this. */
const val NEEDS_KEY = "needs-key:"

class FormField(val key: String, val label: String, val choice: Boolean, val choices: List<Pair<String, String>>)

class SecretForm(val name: String, val what: String, val helpUrl: String, val set: Boolean)

/** What a catalogue can be asked. */
class Form(val fields: List<FormField>, val secret: SecretForm?)

data class Entry(val id: String, val title: String, val authors: String, val kind: String, val date: String)

class ResultPage(val entries: List<Entry>, val number: Int, val more: Boolean, val total: Int?)

class Link(val label: String, val url: String) {
    val name: String get() = label.ifEmpty { url.substringAfterLast('/') }
}

class Sheet(
    val title: String,
    val authors: List<String>,
    val date: String,
    val kind: String,
    val platforms: List<String>,
    val description: String,
    val screenshot: String?,
    /** The best first: the files, then the web pages. */
    val links: List<Link>,
)

/** The online catalogues, asked through the native side, and bemu's own list of games. Slow: not for the main thread. */
class Catalogues(private val games: Games) {
    fun form(source: String): Answer<Form> =
        if (source == Games.SOURCE) Answer(Form(emptyList(), null)) else parseForm(Native.catalogueFields(source))

    fun search(source: String, text: String, fields: Map<String, String>, page: Int): Answer<ResultPage> {
        if (source == Games.SOURCE) return Answer(games.search(text).map { it.entry }.let { ResultPage(it, 0, false, it.size) })
        return parsePage(Native.catalogueSearch(source, JSONObject().put("text", text).put("fields", JSONObject(fields)).toString(), page))
    }

    fun sheet(source: String, id: String): Answer<Sheet> =
        if (source == Games.SOURCE) Answer(games.withId(id)?.sheet) else parseSheet(Native.catalogueSheet(source, id))

    fun image(source: String, url: String): ByteArray? = Native.catalogueImage(asked(source, url), url)

    fun resolve(source: String, link: Link): Followed = parseFollowed(Native.catalogueResolve(asked(source, link.url), link.label, link.url))

    /** The catalogue of the native side that follows [url]. */
    private fun asked(source: String, url: String): String =
        if (source != Games.SOURCE) source else if ("cpcrulez.fr/" in url) "rulez" else "nvg"
}

/** What following a link gave. */
sealed class Followed {
    class File(val name: String, val token: Long) : Followed()
    class Captcha(val state: String, val token: Long) : Followed()
    class WebPage(val url: String) : Followed()
    class Failed(val error: String) : Followed()
}

/** An answer of the native side read, or why there is none. */
class Answer<T>(val value: T?, val error: String = "")

private fun <T> answer(json: String, read: (JSONObject) -> T): Answer<T> = try {
    val o = JSONObject(json)
    if (o.has("error")) Answer(null, o.getString("error")) else Answer(read(o))
} catch (e: Exception) {
    Answer(null, e.message ?: "unreadable answer")
}

private fun <T> JSONArray?.map(read: (JSONObject) -> T): List<T> =
    if (this == null) emptyList() else (0 until length()).map { read(getJSONObject(it)) }

private fun JSONArray?.strings(): List<String> =
    if (this == null) emptyList() else (0 until length()).map { getString(it) }

fun parseForm(json: String): Answer<Form> = answer(json) { o ->
    Form(
        o.getJSONArray("fields").map { f ->
            FormField(
                f.getString("key"),
                f.getString("label"),
                f.getString("kind") == "choice",
                f.optJSONArray("choices").map { it.getString("value") to it.getString("label") },
            )
        },
        o.optJSONObject("secret")?.let {
            SecretForm(it.getString("name"), it.optString("what"), it.optString("help_url"), it.optBoolean("set"))
        },
    )
}

fun parsePage(json: String): Answer<ResultPage> = answer(json) { o ->
    ResultPage(
        o.getJSONArray("entries").map {
            Entry(it.getString("id"), it.getString("title"), it.optString("authors"), it.optString("kind"), it.optString("date"))
        },
        o.getInt("number"),
        o.getBoolean("more"),
        if (o.isNull("total")) null else o.getInt("total"),
    )
}

fun parseSheet(json: String): Answer<Sheet> = answer(json) { o ->
    Sheet(
        o.optString("title"),
        o.optJSONArray("authors").strings(),
        o.optString("date"),
        o.optString("kind"),
        o.optJSONArray("platforms").strings(),
        o.optString("description"),
        if (o.isNull("screenshot")) null else o.getString("screenshot"),
        o.getJSONArray("links").map { Link(it.optString("label"), it.getString("url")) },
    )
}

fun parseFollowed(json: String): Followed {
    val answer = answer(json) { o ->
        when (o.getString("type")) {
            "file" -> Followed.File(o.getString("name"), o.getLong("token"))
            "captcha" -> Followed.Captcha(o.getString("state"), o.getLong("token"))
            "page" -> Followed.WebPage(o.getString("url"))
            else -> Followed.Failed("unknown answer")
        }
    }
    return answer.value ?: Followed.Failed(answer.error)
}

/** Whether a production of this [kind], found on [shelf], is watched: the controls stay away. */
fun isWatched(shelf: Shelf, kind: String): Boolean =
    shelf == Shelf.DEMOS && listOf("game", "tool", "utility").none { kind.contains(it, ignoreCase = true) }
