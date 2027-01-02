package org.bemu.droid

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.assertNotNull
import org.junit.Test
import java.util.Locale

class StickTest {
    @Test
    fun theStickHasEightDirectionsAndADeadZone() {
        val r = 100f
        assertEquals(0, stickBits(10f, 10f, r))
        assertEquals(Joystick.RIGHT, stickBits(80f, 0f, r))
        assertEquals(Joystick.LEFT, stickBits(-80f, 5f, r))
        // y goes down on the screen
        assertEquals(Joystick.UP, stickBits(0f, -80f, r))
        assertEquals(Joystick.DOWN, stickBits(0f, 80f, r))
        assertEquals(Joystick.UP or Joystick.RIGHT, stickBits(60f, -60f, r))
        assertEquals(Joystick.DOWN or Joystick.LEFT, stickBits(-60f, 60f, r))
        assertEquals(Joystick.DOWN or Joystick.RIGHT, stickBits(60f, 60f, r))
        assertEquals(Joystick.UP or Joystick.LEFT, stickBits(-60f, -60f, r))
    }
}

class SettingsTest {
    @Test
    fun aPhoneGetsTheRomsOfItsLanguageElseTheEnglishOnes() {
        for (tag in listOf("fr-FR", "fr-CA", "fr-BE", "fr")) {
            assertEquals(tag, "fr", Settings.languageFor(Locale.forLanguageTag(tag)))
        }
        for (tag in listOf("en-US", "en-GB", "de-DE", "it-IT", "ja-JP")) {
            assertEquals(tag, "en", Settings.languageFor(Locale.forLanguageTag(tag)))
        }
        assertEquals("es", Settings.languageFor(Locale.forLanguageTag("es-ES")))
        assertEquals("dk", Settings.languageFor(Locale.forLanguageTag("da-DK")))
    }

    @Test
    fun theLanguageFollowsThePhoneUnlessChosen() {
        val auto = Settings()
        assertEquals("fr", auto.language(Locale.FRANCE))
        assertEquals("en", auto.language(Locale.GERMANY))
        assertEquals("en", auto.copy(languageChoice = "en").language(Locale.FRANCE))
        assertEquals("fr", auto.copy(languageChoice = "fr").language(Locale.US))
    }

    @Test
    fun onlyHardwareAndRomChangesRequireRestart() {
        // the extensions are off by default: a change is turning them off from on
        val settings = Settings(m4 = true, m4Wifi = true, rulezcharge = true, unidos = true)
        val live = listOf(
            settings.copy(monitor = "raw"), settings.copy(joystick = false), settings.copy(audio = false),
            settings.copy(autorun = false), settings.copy(vibrate = false),
            settings.copy(languageChoice = "en"),
        )
        val hardware = listOf(
            settings.copy(model = "464"), settings.copy(crtc = "0"), settings.copy(languageChoice = "fr"),
            settings.copy(m4 = false), settings.copy(m4Wifi = false),
            settings.copy(rulezcharge = false), settings.copy(unidos = false),
            settings.copy(playcity = true),
        )
        live.forEach { assertEquals(false, settings.requiresRestart(it, Locale.US)) }
        hardware.forEach { assertEquals(true, settings.requiresRestart(it, Locale.US)) }
    }

    @Test
    fun theSettingsAreSavedAndReadBack() {
        val s = Settings(
            model = "464", languageChoice = "fr", crtc = "1B", monitor = "gt65", m4 = true, m4Wifi = true, rulezcharge = true,
            unidos = true, playcity = true, vibrate = false, joystick = false, speed = true,
            landscape = ControlLayout.LANDSCAPE.with(ControlLayout.FIRE, Spot(0.5f, 0.25f, 1.5f)).plusKey("P", 27),
        )
        assertEquals(s, Settings.fromPrefsJson(s.toPrefsJson()))
        // the settings of the first version ("language" saved as English by default, "display"):
        // the language follows the phone from now on
        val old = Settings.fromPrefsJson("""{"model":"6128","language":"en","display":"raw"}""")
        assertNotNull(old)
        assertEquals(Settings.AUTO, old!!.languageChoice)
        assertEquals("fr", old.language(Locale.FRANCE))
        assertEquals("en", old.language(Locale.US))
        assertEquals("raw", old.monitor)
        // the one before this one: the CTM or not
        assertEquals("raw", Settings.fromPrefsJson("""{"ctm":false,"m4":true}""")!!.monitor)
        assertEquals("ctm", Settings.fromPrefsJson("""{"ctm":true}""")!!.monitor)
        // (an extension already chosen is kept)
        assertEquals(true, Settings.fromPrefsJson("""{"ctm":false,"m4":true}""")!!.m4)
    }

    @Test
    fun theEngineGetsOnlyTheKeysItKnows() {
        // rust/src/config.rs refuses unknown fields
        val keys = org.json.JSONObject(Settings().toEngineJson(Locale.US)).keys().asSequence().toSet()
        assertEquals(
            setOf("model", "language", "display", "m4", "m4Wifi", "rulezcharge", "unidos", "playcity", "autorun", "audio", "driveSounds", "keyboardSounds", "mouse"),
            keys,
        )
        val chosen = org.json.JSONObject(Settings(crtc = "1B", monitor = "mm12").toEngineJson(Locale.US))
        assertEquals("1B", chosen.getString("crtc"))
        assertEquals("mm12", chosen.getString("display"))
    }
}

class KeyboardTest {
    private val legends = parseKeyLegends(
        // what Native.keyLegends gives: line = the key's number
        List(80) { "" }.toMutableList().apply {
            this[69] = "a\tA"
            this[64] = "&\t1"
            this[65] = "é\t2"
        }.joinToString("\n"),
    )

    @Test
    fun theKeycapsShowTheFirmwaresLegends() {
        assertEquals("A", keycapText(CpcKey("Q", 69), legends))
        assertEquals("1\n&", keycapText(CpcKey("1", 64), legends))
        assertEquals("2\né", keycapText(CpcKey("2", 65), legends))
        // the named keys keep their names; a key without a legend its label
        assertEquals("RET", keycapText(CpcKey("RET", 18), legends))
        assertEquals("Z", keycapText(CpcKey("Z", 71), legends))
    }

    @Test
    fun aFingerPressesTheKeyItIsOnOrNearlyTouches() {
        val board = boardsOf("6128").wide
        assertEquals(67, board.at(2f, 1.5f)!!.key.number)
        // RETURN takes two rows, and its lower half is narrower: ] is beside it
        assertEquals(Keys.RETURN, board.at(13.6f, 1.5f)!!.key.number)
        assertEquals(19, board.at(13.6f, 2.6f)!!.key.number)
        assertEquals(Keys.RETURN, board.at(14.5f, 2.6f)!!.key.number)
        // between the blocks: the nearer one
        assertEquals(79, board.at(15.05f, 0.5f)!!.key.number)
        assertEquals(10, board.at(15.13f, 0.5f)!!.key.number)
        // the corner of the 664's square belongs to the side it is nearer to
        val square = boardsOf("664").side
        assertEquals("↑", square.at(0.6f, 0.7f)?.key?.label)
        assertEquals("←", square.at(0.2f, 1.1f)?.key?.label)
        assertEquals("COPY", square.at(1.5f, 2f)?.key?.label)
        // no key is over another one, on any machine, and each has every key of the matrix
        for (boards in Settings.MODELS.map(::boardsOf)) {
            for (board in listOf(boards.main, boards.side, boards.wide)) {
                for (a in board.keys) {
                    val (x, y) = a.x + a.key.width / 2 to a.y + if (a.isSide) a.height / 2 else 0.5f
                    assertEquals(a, board.keys.single { it.distance(x, y) == 0f })
                    assertEquals(true, a.right <= board.width + 0.001f && a.bottom <= board.height)
                }
            }
            assertEquals((0..71).toSet() + 79, boards.wide.keys.map { it.key.number }.toSet())
            assertEquals(
                boards.wide.keys.map { it.key.number }.sorted(),
                (boards.main.keys + boards.side.keys).map { it.key.number }.sorted(),
            )
        }
    }

    private val told = mutableListOf<String>()
    private val held = HeldKeys { number, down -> told += "$number${if (down) "+" else "-"}" }

    @Test
    fun shiftTouchedStaysDownForTheNextKey() {
        held.press(1, Keys.SHIFT)
        held.release(1)
        assertEquals(setOf(Keys.SHIFT), held.down)
        held.press(2, 69)
        held.release(2)
        assertEquals(listOf("21+", "69+", "69-", "21-"), told)
        assertEquals(emptySet<Int>(), held.down)
    }

    @Test
    fun shiftHeldServesEveryKeyUntilItIsLetGo() {
        held.press(1, Keys.SHIFT)
        for (finger in 2L..3L) {
            held.press(finger, 69)
            held.release(finger)
        }
        held.release(1)
        assertEquals(listOf("21+", "69+", "69-", "69+", "69-", "21-"), told)
    }

    @Test
    fun shiftTouchedTwiceComesUp() {
        repeat(2) {
            held.press(1, Keys.SHIFT)
            held.release(1)
        }
        assertEquals("21-", told.last())
        assertEquals(emptySet<Int>(), held.down)
    }

    @Test
    fun aKeyboardThatGoesLetsEverythingGo() {
        held.press(1, Keys.CONTROL)
        held.release(1)
        held.press(2, 69)
        held.releaseAll()
        assertEquals(setOf("23-", "69-"), told.takeLast(2).toSet())
    }

    @Test
    fun theAutorunTextIsShownPlainly() {
        assertEquals("RUN\"DISC", MainActivity.plain("RUN\"DISC\\(RET)"))
        assertEquals("|TAPE RUN\"", MainActivity.plain("|TAPE\\(RET)RUN\"\\(RET)\\(WAIT 1)\\(RET)"))
    }
}

class DiscsTest {
    @Test
    fun theDiscsAtHandAreReadWithTheOneInTheDrive() {
        val json = """{"discs":[{"name":"Game (disc 1).dsk","in_drive":false},{"name":"Game (disc 2).dsk","in_drive":true}],"side":null}"""
        val atHand = DiscsAtHand.parse(json)
        assertEquals(
            listOf(DiscAtHand("Game (disc 1).dsk", false), DiscAtHand("Game (disc 2).dsk", true)),
            atHand.discs,
        )
        assertEquals(null, atHand.side)
        // a disc of two sides in a 3" drive: the side up
        assertEquals("B", DiscsAtHand.parse("""{"discs":[{"name":"two.dsk","in_drive":true}],"side":"B"}""").side)
    }

    @Test
    fun nothingIsAtHandWithoutAnEmulatorOrADisc() {
        assertEquals(DiscsAtHand(), DiscsAtHand.parse("{}"))
        assertEquals(DiscsAtHand(), DiscsAtHand.parse("""{"discs":[],"side":null}"""))
        assertEquals(DiscsAtHand(), DiscsAtHand.parse("not json"))
    }

    @Test
    fun aDiscChangeIsSaidPlainly() {
        assertEquals(Said(R.string.in_drive, listOf("Game (disc 2).dsk")), discMessage("ok:Game (disc 2).dsk"))
        assertEquals(Said(R.string.failed_not_disc), discMessage("error:notes.txt: not a disc (only a disc goes in the drive of a running machine)"))
    }
}

class ControlLayoutTest {
    @Test
    fun aControlStaysOnTheScreenAndCanAlwaysBeTouched() {
        val spot = Spot(0.9f, 0.1f).moved(0.5f, -0.5f)
        assertEquals(Spot(1f, 0f), spot)
        assertEquals(Spot.MAX_SCALE, spot.resized(100f).scale)
        assertEquals(Spot.MIN_SCALE, spot.resized(0.001f).scale)
    }

    @Test
    fun keysAreAddedOnceMovedAndRemoved() {
        val layout = ControlLayout.LANDSCAPE.copy(keys = emptyList()).plusKey("P", 27).plusKey("Q", 67)
        assertEquals(layout, layout.plusKey("P", 27))
        val moved = layout.with(ControlLayout.KEY + 1, Spot(0.2f, 0.3f))
        assertEquals(Spot(0.2f, 0.3f), moved.spot(ControlLayout.KEY + 1))
        assertEquals(listOf("Q"), moved.without(ControlLayout.KEY).keys.map { it.label })
        // the stick and the fire buttons cannot be removed
        assertEquals(moved, moved.without(ControlLayout.STICK))
    }

    @Test
    fun aDamagedLayoutIsRepaired() {
        val saved = org.json.JSONObject("""{"stick":{"x":7,"y":-2,"scale":0},"keys":[{"label":"?","number":200}]}""")
        val layout = ControlLayout.fromJson(saved, ControlLayout.PORTRAIT)
        assertEquals(Spot(1f, 0f, Spot.MIN_SCALE), layout.stick)
        assertEquals(ControlLayout.PORTRAIT.fire, layout.fire)
        assertEquals(emptyList<KeyButton>(), layout.keys)
    }

    @Test
    fun everyKeyOfTheCpcCanBeAButton() {
        // the 80 numbers of the matrix but the joystick's own line (72 to 78)
        assertEquals((0..71).toSet() + 79, ALL_KEYS.map { it.number }.toSet())
    }
}

class GamepadTest {
    @Test
    fun theMainButtonIsTheOneOfAOneButtonJoystick() {
        assertEquals(PadAction.Joy(Joystick.FIRE2), padAction(android.view.KeyEvent.KEYCODE_BUTTON_A))
        assertEquals(PadAction.Panel, padAction(android.view.KeyEvent.KEYCODE_BUTTON_SELECT))
        assertEquals(null, padAction(android.view.KeyEvent.KEYCODE_VOLUME_UP))
    }

    @Test
    fun theStickAndTheHatBothGiveDirections() {
        assertEquals(0, axisBits(0.2f, -0.2f, 0f, 0f))
        assertEquals(Joystick.RIGHT, axisBits(1f, 0f, 0f, 0f))
        assertEquals(Joystick.UP, axisBits(0f, 0f, 0f, -1f))
        assertEquals(Joystick.LEFT or Joystick.DOWN, axisBits(-0.8f, 0.8f, 0f, 0f))
    }

    @Test
    fun eachGamepadIsAPlayer() {
        val connected = mutableSetOf(7, 9, 11)
        val pads = Gamepads { it in connected }
        pads.button(9, Joystick.FIRE2, true)
        assertEquals(true, pads.isNew(7))
        pads.stick(7, Joystick.LEFT)
        pads.button(7, Joystick.FIRE1, true)
        assertEquals(listOf(0, 1), listOf(9, 7).map(pads::player))
        assertEquals(Joystick.FIRE2, pads.held(0))
        assertEquals(Joystick.LEFT or Joystick.FIRE1, pads.held(1))
        assertEquals("nothing new", false, pads.stick(7, Joystick.LEFT))
        // a third one plays with the first, and lets go of what it holds only
        pads.stick(11, Joystick.UP)
        assertEquals(Joystick.FIRE2 or Joystick.UP, pads.held(0))
        pads.stick(11, 0)
        assertEquals(Joystick.FIRE2, pads.held(0))
        // the second one left: its place is free, with nothing held
        connected += 13
        connected -= 7
        assertEquals(1, pads.player(13))
        assertEquals(0, pads.held(1))
        pads.letGo()
        assertEquals(0, pads.held(0))
    }

    @Test
    fun aThumbTakenOffByTheScreenReleasesTheStick() {
        val sent = mutableListOf<Int>()
        val state = JoystickState(sent::add)
        state.release()
        assertEquals(emptyList<Int>(), sent)
        state.directions(Joystick.UP)
        state.fire(Joystick.FIRE2, true)
        state.release()
        assertEquals(listOf(Joystick.UP, Joystick.UP or Joystick.FIRE2, 0), sent)
    }
}

class RewindTest {
    @Test
    fun thePastIsGoneThroughStepByStep() {
        assertEquals(null, Rewinding.of(0f))
        assertEquals(null, Rewinding.of(0.4f))
        val past = Rewinding.of(1.6f)!!
        assertEquals(3, past.steps)
        assertEquals(0f, past.ago)
        assertEquals(0.5f, past.to(1).ago)
        assertEquals(past, past.to(-1))
        assertEquals(1.5f, past.to(9).ago)
    }
}

class LibraryTest {
    private val root = java.nio.file.Files.createTempDirectory("library").toFile()
    private val library = Library(java.io.File(root, "library"))

    @org.junit.After
    fun clean() {
        root.deleteRecursively()
    }

    @Test
    fun aProgramIsThereOnceWhateverItsName() {
        val gryzor = library.add("../Gryzor_(1987).dsk", byteArrayOf(1, 2), now = 10)
        assertEquals("Gryzor (1987)", gryzor.title)
        assertEquals("Gryzor_(1987).dsk", gryzor.file)
        library.add("klax.zip", byteArrayOf(3), now = 20)
        assertEquals(listOf("klax", "Gryzor (1987)"), library.programs().map { it.title })
        // opened again under another name: the same one, the last opened
        library.favourite(gryzor, true)
        val again = library.add("copy.dsk", byteArrayOf(1, 2), now = 30)
        assertEquals(gryzor.id, again.id)
        assertEquals(true, again.favourite)
        assertEquals(listOf("Gryzor (1987)", "klax"), library.programs().map { it.title })
        assertEquals(byteArrayOf(1, 2).toList(), again.medium.readBytes().toList())
        library.remove(again)
        assertEquals(listOf("klax"), library.programs().map { it.title })
        assertEquals(null, library.find(gryzor.id))
    }

    @Test
    fun theRecentFilesOfTheVersionsBeforeArePrograms() {
        val recent = java.io.File(root, "recent").apply { mkdirs() }
        java.io.File(recent, "old.dsk").apply { writeBytes(byteArrayOf(1)) }.setLastModified(1_000_000)
        java.io.File(recent, "new.cdt").apply { writeBytes(byteArrayOf(2)) }.setLastModified(2_000_000)
        library.migrate(recent)
        assertEquals(listOf("new" to 2_000_000L, "old" to 1_000_000L), library.programs().map { it.title to it.played })
        assertEquals(false, recent.exists())
        library.migrate(recent)
        assertEquals(2, library.programs().size)
    }

    @Test
    fun aDamagedProgramIsNotShownAndTheSearchPutsFavouritesFirst() {
        val a = library.add("Rick Dangerous.dsk", byteArrayOf(1), now = 1)
        val b = library.add("Rick Dangerous 2.dsk", byteArrayOf(2), now = 2)
        library.add("Turrican.dsk", byteArrayOf(3), now = 3)
        library.favourite(a, true)
        assertEquals(listOf(a.id, b.id), Library.search(library.programs(), "danger RICK").map { it.id })
        java.io.File(b.folder, "meta.json").writeText("{")
        assertEquals(2, library.programs().size)
    }

    /** A machine saved in [folder], that holds [what]. */
    private fun save(folder: java.io.File, what: String, at: Long) {
        folder.mkdirs()
        java.io.File(folder, "state.sna").writeText(what)
        java.io.File(folder, "state.json").apply { writeText("{}") }.setLastModified(at)
    }

    private fun saved(folder: java.io.File) = java.io.File(folder, "state.sna").readText()

    private fun backup(settings: Settings = Settings()) =
        java.io.ByteArrayOutputStream().also { assertEquals(library.programs().size, Backup.write(library, settings, it, java.io.File(root, "room"))) }.toByteArray()

    private fun bring(bytes: ByteArray, to: Library) = Backup.read(bytes.inputStream(), to, java.io.File(root, "room"))

    @Test
    fun aBackupComesBackOnAnotherPhone() {
        val gryzor = library.add("Gryzor.dsk", byteArrayOf(1, 2), now = 10)
        library.favourite(gryzor, true)
        save(gryzor.auto, "left", 5_000_000)
        save(gryzor.slot(4), "fourth", 6_000_000)
        library.add("klax.dsk", byteArrayOf(3), now = 20)
        val other = Library(java.io.File(root, "other"))
        val brought = bring(backup(Settings(monitor = "gt65", vibrate = false)), other)
        assertEquals(2, brought.programs)
        assertEquals(Settings(monitor = "gt65", vibrate = false), brought.settings)
        assertEquals(listOf("klax" to 20L, "Gryzor" to 10L), other.programs().map { it.title to it.played })
        val there = other.find(gryzor.id)!!
        assertEquals(true, there.favourite)
        assertEquals(byteArrayOf(1, 2).toList(), there.medium.readBytes().toList())
        assertEquals("left" to "fourth", saved(there.auto) to saved(there.slot(4)))
        assertEquals(5_000_000, Program.savedAt(there.auto))
        assertEquals(false, java.io.File(root, "room").exists())
    }

    @Test
    fun aBackupNeverTakesTheMoreRecentAway() {
        val gryzor = library.add("Gryzor.dsk", byteArrayOf(1, 2), now = 10)
        library.favourite(gryzor, true)
        save(gryzor.auto, "old left", 5_000_000)
        save(gryzor.slot(1), "new first", 9_000_000)
        val backup = backup()
        val other = Library(java.io.File(root, "other"))
        val there = other.add("mine.dsk", byteArrayOf(1, 2), now = 30)
        save(there.auto, "new left", 7_000_000)
        save(there.slot(1), "old first", 8_000_000)
        save(there.slot(2), "only here", 1_000_000)
        other.add("klax.dsk", byteArrayOf(3), now = 20)
        bring(backup, other)
        assertEquals(listOf("mine", "klax"), other.programs().map { it.title })
        assertEquals(true, other.find(gryzor.id)!!.favourite)
        assertEquals(listOf("new left", "new first", "only here"), listOf(there.auto, there.slot(1), there.slot(2)).map(::saved))
    }

    @Test
    fun aDamagedProgramIsLeftOutOfTheBackup() {
        val gryzor = library.add("Gryzor.dsk", byteArrayOf(1, 2), now = 10)
        library.add("klax.dsk", byteArrayOf(3), now = 20)
        gryzor.medium.writeBytes(byteArrayOf(9))
        val out = java.io.ByteArrayOutputStream()
        assertEquals(1, Backup.write(library, Settings(), out, java.io.File(root, "room")))
        val other = Library(java.io.File(root, "other"))
        assertEquals(1, bring(out.toByteArray(), other).programs)
        assertEquals(listOf("klax"), other.programs().map { it.title })
    }

    @Test
    fun aFileThatIsNoWholeBackupChangesNothing() {
        library.add("Gryzor.dsk", ByteArray(5000) { (it * it).toByte() }, now = 10)
        library.add("klax.dsk", byteArrayOf(3), now = 20)
        val backup = backup()
        val other = Library(java.io.File(root, "other"))
        fun zip(vararg files: Pair<String, String>) = java.io.ByteArrayOutputStream().also { out ->
            java.util.zip.ZipOutputStream(out).use { zip ->
                for ((name, text) in files) {
                    zip.putNextEntry(java.util.zip.ZipEntry(name))
                    zip.write(text.toByteArray())
                }
            }
        }.toByteArray()
        val head = """{"version":1,"programs":1,"settings":"{}"}"""
        val id = "0123456789abcdef0123456789abcdef"
        val meta = """{"file":"a.dsk"}"""
        listOf(
            ByteArray(0),
            "a disc".toByteArray(),
            backup.copyOf(backup.size / 2),
            zip("game.dsk" to "disc"),
            zip("bemu.json" to head),
            zip("bemu.json" to head.replace("1,\"p", "2,\"p")),
            // (not the program it says, and names that go elsewhere)
            zip("bemu.json" to head, "$id/medium" to "a", "$id/meta.json" to meta),
            // (a small zip, much too big once out of it)
            zip("bemu.json" to head + " ".repeat(2 shl 20)),
            zip("bemu.json" to head, "$id/meta.json" to meta + " ".repeat(2 shl 20)),
            zip("bemu.json" to head, "../$id/medium" to "a", "$id/../../evil" to "a"),
        ).forEachIndexed { index, bytes ->
            assertEquals("$index", null, runCatching { bring(bytes, other) }.getOrNull())
        }
        assertEquals(0, other.programs().size)
        assertEquals(listOf("library"), root.list()!!.sorted())
    }

    @Test
    fun aProgramIsRenamedAndGetsItsFilesNameBack() {
        val program = library.add("batmamov.dsk", byteArrayOf(1))
        library.rename(program, " Batman The Movie ")
        assertEquals("Batman The Movie", library.find(program.id)!!.title)
        library.rename(program, " ")
        assertEquals("batmamov", library.find(program.id)!!.title)
        assertTrue(Shortcuts.isId(program.id))
        assertEquals(false, Shortcuts.isId("../" + program.id))
    }

    @Test
    fun theKindsShownAreThoseThatMakeAChoice() {
        val demo = library.add("a.dsk", byteArrayOf(1), about = About("A", watched = true))
        val game = library.add("b.dsk", byteArrayOf(2), about = About("B", watched = false))
        fun kinds(vararg programs: Program) = Kind.of(programs.toList()) { it.game }
        assertEquals(emptyList<Kind>(), kinds(demo))
        assertEquals(listOf(Kind.ALL, Kind.GAMES, Kind.DEMOS), kinds(demo, game))
        assertEquals(listOf(Kind.ALL, Kind.FAVOURITES), kinds(game, game.copy(favourite = true)))
    }

    @Test
    fun aProgramSavedComesBackOnItsMachineAndTheChoiceOfTheUserStays() {
        val chosen = Settings(model = "6128plus", monitor = "gt65", m4 = true)
        val own = chosen.withMachineOf(
            """{"model":"464","crtc":1,"language":"en","display":"raw","m4":false,"audio":false}""", Locale.US,
        )
        assertEquals(chosen.copy(model = "464", crtc = "1", m4 = false), own)
        assertEquals("1B", chosen.withMachineOf("""{"model":"464","crtc":"1B"}""", Locale.US).crtc)
        assertEquals(Settings.AUTO, chosen.withMachineOf("""{"crtc":null}""", Locale.US).crtc)
        assertEquals("fr", chosen.withMachineOf("""{"language":"fr"}""", Locale.US).languageChoice)
    }
}

/** What the online catalogues answer. */
class CatalogueTest {
    @Test
    fun theAnswersAreRead() {
        val form = parseForm("""{"name": "Demozoo", "fields": [{"key": "type", "label": "Type", "kind": "choice",
            "choices": [{"value": "", "label": "all"}, {"value": "1", "label": "demo"}]}],
            "secret": {"name": "demozoo", "what": "key", "help_url": "https://x", "set": false}}""").value!!
        assertEquals(listOf("" to "all", "1" to "demo"), form.fields.single().choices)
        assertEquals(false, form.secret!!.set)
        val page = parsePage("""{"entries": [{"id": "1", "title": "Batman Forever", "authors": "Batman Group", "kind": "demo",
            "date": "2011"}], "number": 0, "more": true, "total": null}""").value!!
        assertEquals(Entry("1", "Batman Forever", "Batman Group", "demo", "2011"), page.entries.single())
        assertEquals(null, page.total)
        assertEquals("$NEEDS_KEY a key", parsePage("""{"error": "$NEEDS_KEY a key"}""").error)
        assertEquals(null, parseSheet("no json").value)
        val sheet = parseSheet("""{"title": "T", "authors": ["A"], "links": [{"label": "", "url": "http://x/t.dsk"}], "screenshot": null}""").value!!
        assertEquals("t.dsk", sheet.links.single().name)
        assertEquals(null, sheet.screenshot)
        assertEquals("t.zip", (parseFollowed("""{"type": "file", "name": "t.zip", "token": 3}""") as Followed.File).name)
        assertEquals("gone", (parseFollowed("""{"error": "gone"}""") as Followed.Failed).error)
    }

    @Test
    fun aDemoIsWatchedAGameIsPlayed() {
        assertEquals(true, isWatched(Shelf.DEMOS, "Demo, 64K Intro"))
        assertEquals(false, isWatched(Shelf.DEMOS, "Game"))
        assertEquals(false, isWatched(Shelf.GAMES, ""))
        val root = java.nio.file.Files.createTempDirectory("library").toFile()
        val library = Library(root)
        val demo = library.add("bf.dsk", byteArrayOf(1), about = About("Batman Forever", watched = true))
        assertEquals("Batman Forever", library.find(demo.id)!!.title)
        assertEquals(false, library.find(demo.id)!!.joystick)
        library.joystick(demo, true)
        assertEquals(true, library.find(demo.id)!!.joystick)
        // a file opened from the phone: as the settings say
        assertEquals(null, library.find(library.add("gryzor.dsk", byteArrayOf(2)).id)!!.joystick)
        root.deleteRecursively()
    }

    @Test
    fun aProductionOfTheCpcPlusStartsOnOne() {
        assertEquals("6128plus", modelFor(listOf("Amstrad Plus")))
        assertEquals("6128plus", modelFor(listOf("Amstrad CPC", "Amstrad Plus")))
        assertEquals(null, modelFor(listOf("Amstrad CPC", "C16/116/plus4")))
        assertEquals(null, modelFor(emptyList()))
        assertEquals("6128plus", Settings(model = "464").on("6128plus").model)
        assertEquals("464plus", Settings(model = "464plus").on("6128plus").model)
        assertEquals("464", Settings(model = "464").on(null).model)
        val root = java.nio.file.Files.createTempDirectory("library").toFile()
        val library = Library(root)
        // (opened from the phone first: what the catalogue says after is kept)
        assertEquals(null, library.add("bugs.zip", byteArrayOf(1)).model)
        val bugs = library.add("bugs.zip", byteArrayOf(1), about = About("Bugs", true, "6128plus"))
        assertEquals("6128plus", library.find(bugs.id)!!.model)
        assertEquals("6128plus", library.add("bugs.zip", byteArrayOf(1)).model)
        root.deleteRecursively()
    }

    @Test
    fun aProgramKeepsTheMachineTheUserChoseForIt() {
        val root = java.nio.file.Files.createTempDirectory("library").toFile()
        val library = Library(root)
        val demo = library.add("demo.dsk", byteArrayOf(1), about = About("Demo", true, "6128plus"))
        val chosen = Settings(crtc = "1", ram = "576")
        // (a CPC+ has no CRTC 1)
        assertEquals(Machine("6128plus", Settings.AUTO, "576"), chosen.on(demo).machine)
        library.machine(demo, Machine("6128", "2", "4160"))
        // (the catalogue says its model again)
        library.add("demo.dsk", byteArrayOf(1), about = About("Demo", true, "6128plus"))
        assertEquals(Machine("6128", "2", "4160"), chosen.on(library.holding(byteArrayOf(1))!!).machine)
        assertEquals(null, library.holding(byteArrayOf(2)))
        root.deleteRecursively()
    }

    @Test
    fun aModelAndItsCrtcAreOfACpcThatWasMade() {
        for (model in Settings.MODELS) for (crtc in Settings.CRTCS) {
            val byModel = Settings(crtc = crtc).withModel(model)
            val byCrtc = Settings(model = model).withCrtc(crtc)
            assertEquals(model, byModel.model)
            assertEquals(crtc, byCrtc.crtc)
            assertTrue(Settings.made(byModel.model, byModel.crtc) && Settings.made(byCrtc.model, byCrtc.crtc))
        }
        assertEquals("464plus", Settings(model = "464").withCrtc("3").model)
        assertEquals("464", Settings(model = "464plus").withCrtc("0").model)
    }

    @Test
    fun theDiscOfADemoIsNotHurried() {
        val root = java.nio.file.Files.createTempDirectory("library").toFile()
        val library = Library(root)
        fun game(byte: Byte, about: About?) = library.find(library.add("a.dsk", byteArrayOf(byte), about = about).id)!!.game
        assertEquals(true, game(1, About("A game", false)))
        assertEquals(false, game(2, About("A demo", true)))
        assertEquals(null, game(3, null))
        // (opened again from the phone: still the game of the catalogue)
        assertEquals(true, game(1, null))
        assertEquals(listOf(2, 1), listOf(true, false).map(Settings()::waits))
        assertEquals(0, Settings(hurry = false).waits(true))
        assertEquals(false, Settings.fromPrefsJson(Settings(hurry = false).toPrefsJson())!!.hurry)
        root.deleteRecursively()
    }

    @Test
    fun theRamIsSavedAndGivenToTheEmulator() {
        val more = Settings(ram = "4160")
        assertEquals(4160, JSONObject(more.toEngineJson(Locale.US)).getInt("ramKb"))
        assertTrue(!JSONObject(Settings().toEngineJson(Locale.US)).has("ramKb"))
        assertTrue(!JSONObject(more.copy(model = "gx4000").toEngineJson(Locale.US)).has("ramKb"))
        assertEquals(more, Settings.fromPrefsJson(more.toPrefsJson()))
        assertTrue(more.requiresRestart(Settings(), Locale.US))
        assertEquals("576", Settings().withMachineOf("""{"ramKb":576}""", Locale.US).ram)
        assertEquals(Settings.AUTO, more.withMachineOf("""{"ramKb":null}""", Locale.US).ram)
    }

    @Test
    fun theDemosAreShownOneAfterTheOther() {
        val demos = listOf("a", "missing", "b", "broken", "c").map { Found(Shelf.DEMOS, "pouet", Entry(it, it, "", "demo", "")) }
        fun show(seen: MutableList<String>, fetched: MutableList<String>, last: Int) = Show(
            demos,
            fetch = { fetched += it.entry.id; if (it.entry.id == "missing") null else Ready(it.entry.id, ByteArray(0), About(it.entry.title, true)) },
            start = { _, ready -> ready.name != "broken" },
            watch = {
                seen += it.shown!!.entry.id
                // (the next one is fetched meanwhile)
                yield()
                if (seen.size == last) throw CancellationException()
            },
        )
        val (seen, fetched) = mutableListOf<String>() to mutableListOf<String>()
        runBlocking { launch { show(seen, fetched, 7).run() } }
        assertEquals("a b c a b c a", seen.joinToString(" "))
        assertEquals("a missing b broken c a b c a b", fetched.joinToString(" "))
        // nothing can be shown: it ends
        var fetches = 0
        runBlocking { Show(demos, { fetches++; null }, { _, _ -> true }, { }).run() }
        assertEquals(demos.size, fetches)
        assertEquals(10, Settings.fromPrefsJson(Settings(showMinutes = 10).toPrefsJson())!!.showMinutes)
        assertEquals(5, Settings.fromPrefsJson("""{"showMinutes":0}""")!!.showMinutes)
    }

    @Test
    fun theLatestDemosAreAskedNowAndThen() {
        val file = java.io.File.createTempFile("latest", "")
        file.delete()
        val asked = mutableListOf<String>()
        var answer = """{"entries": [{"id": "1", "title": "New", "kind": "demo"}, {"id": "2", "title": "A tool", "kind": "tool"}],
            "number": 0, "more": false, "total": null}"""
        // (Demozoo's key is missing: the next one is asked)
        val latest = LatestDemos(file, open = { it != "demozoo" }, ask = { asked += it; answer })
        assertEquals(emptyList<Found>(), latest.kept())
        val start = 1_000_000_000_000L
        val hour = 3_600_000L
        assertEquals(listOf(Found(Shelf.DEMOS, "pouet", Entry("1", "New", "", "demo", ""))), latest.now(start))
        assertEquals(listOf("New"), latest.now(start + hour).map { it.entry.title })
        assertEquals(listOf("pouet"), asked)
        // a day after, without a network: those of the last time
        answer = """{"error": "no network"}"""
        assertEquals(listOf("New"), latest.now(start + 24 * hour).map { it.entry.title })
        answer = """{"entries": [{"id": "3", "title": "Newer", "kind": "intro"}], "number": 0, "more": false}"""
        assertEquals(listOf("Newer"), latest.now(start + 25 * hour).map { it.entry.title })
        assertEquals(listOf("Newer"), latest.kept().map { it.entry.title })
        assertEquals(3, asked.size)
        file.delete()
    }

    @Test
    fun aCartridgeChoosesItsMachine() {
        val running = Running.parse("""{"model": "6128plus", "console": true}""", "6128")
        assertEquals(Running("6128plus", true), running)
        assertEquals(true, running.gxPad)
        assertEquals(false, Running.parse("{}", "464").gxPad)
    }
}

/** The app speaks one language at a time. */
class WordsTest {
    private val main = java.io.File("src/main")

    private fun texts(folder: String): Map<String, String> {
        val document = javax.xml.parsers.DocumentBuilderFactory.newInstance().newDocumentBuilder()
            .parse(java.io.File(main, "res/$folder/strings.xml"))
        val strings = document.getElementsByTagName("string")
        return (0 until strings.length).map { strings.item(it) as org.w3c.dom.Element }
            .filter { it.getAttribute("translatable") != "false" }
            .associate { it.getAttribute("name") to it.textContent }
    }

    private fun report(folder: String): List<String> {
        val items = javax.xml.parsers.DocumentBuilderFactory.newInstance().newDocumentBuilder()
            .parse(java.io.File(main, "res/$folder/strings.xml")).getElementsByTagName("item")
        return (0 until items.length).map { items.item(it).textContent.removeSurrounding("\"") }
    }

    @Test
    fun everyTextIsInBothLanguages() {
        val english = texts("values")
        val french = texts("values-fr")
        assertEquals(english.keys, french.keys)
        val holes = Regex("""%\d\$[sd]""")
        english.forEach { (name, text) ->
            assertEquals(name, holes.findAll(text).map { it.value }.toSet(), holes.findAll(french.getValue(name)).map { it.value }.toSet())
        }
        assertEquals(REPORT, report("values"))
        assertEquals(REPORT.size, report("values-fr").size)
    }

    /** No text written in the code, but for names. */
    @Test
    fun theScreensHaveNoTextOfTheirOwn() {
        val names = setOf("BASIC", "bemu")
        val literal = Regex("""(?:\bText\(|\bToolButton2\(|makeText\([^,]*,|title = |label = )\s*"([^"]*)"""")
        val found = java.io.File(main, "kotlin").walk().filter { it.extension == "kt" }.flatMap { file ->
            literal.findAll(file.readText()).map { it.groupValues[1].replace(Regex("""\$\{[^}]*\}|\$\w+"""), "") }
                .filter { text -> text !in names && text.contains(Regex("[A-Za-z]{3}")) }.map { "${file.name}: $it" }
        }.toList()
        // (a label for the tools, not for the user)
        assertEquals(listOf("PlayerScreen.kt: controls"), found)
    }

    @Test
    fun theWordsOfTheCataloguesAreKnown() {
        // those of the filters of Demozoo, Pouet and NVG
        listOf("all", "demo", "intro", "cracktro", "game", "music disk", "diskmag", "tool", "music", "graphics", "All", "Disk mag",
            "Slideshow", "256 bytes", "4k", "Type", "Year", "Language", "Order", "All games", "Board games", "Type-ins", "Newest",
            "Last added to NVG", "Everything").forEach { assertEquals(it, true, wordOf(it) != null) }
        assertEquals(Said(R.string.word_intro_kilobytes, listOf("64")), wordOf("64K Intro"))
        assertEquals(Said(R.string.word_intro_bytes, listOf("256")), wordOf("256b intro"))
        assertEquals(null, wordOf("Batman Forever"))
        // NVG's genres, in one word of the app or in several
        assertEquals(listOf(Said(R.string.word_platform), Said(R.string.word_shooter)), genres("Platform game/shoot-'em-up"))
        assertEquals(listOf(Said(R.string.word_text_adventure_pictures)), genres("Text adventure with graphics (GAC)"))
        assertEquals(listOf(Said(R.string.word_racing)), genres("Motorbike racing"))
        assertEquals(listOf(Said(R.string.word_clone, listOf("Pac-Man"))), genres("Pac-Man clone"))
        listOf("Starts with", "Memory", "Problems", "Italian", "128K only").forEach { assertEquals(it, true, wordOf(it) != null) }
        assertEquals(R.string.failed_gone, reasonOf("games/a.zip: not in the index of NVG").text)
    }

    @Test
    fun theErrorsAreTold() {
        mapOf(
            "needs-key: Demozoo needs an API key (get one at https://demozoo.org/account/)" to R.string.key_needed,
            "needs-key: Demozoo refused the API key (https://x: HTTP 401)" to R.string.key_refused,
            "https://x: Dns Failed" to R.string.failed_network,
            "error:game.zip: nothing to open in this archive" to R.string.failed_archive,
            "error:notes.txt: not a disc, a cartridge, a snapshot, a tape or an AMSDOS file" to R.string.failed_unknown_file,
            "error:no disc to turn over in drive A" to R.string.failed_turn,
            "something else" to R.string.failed,
        ).forEach { (error, text) -> assertEquals(error, Said(text), reasonOf(error)) }
        assertEquals(Said(R.string.failed_site, listOf("503")), reasonOf("https://x: HTTP 503"))
    }

    @Test
    fun theMeasurementsAreInFrench() {
        val report = "Graphics: Mali-G78 (Vulkan)\nEmulation: 50.1 frames/s (100% of 50.08 Hz)\nCPU emulation: 3.2 ms/frame\nSound: off"
        assertEquals(
            "Graphismes : Mali-G78 (Vulkan)\nÉmulation : 50,1 images/s (100 % de 50,08 Hz)\nÉmulation (processeur) : 3,2 ms/image\nSon : coupé",
            translated(report, report("values-fr"), ',').replace('\u00a0', ' '),
        )
        assertEquals(report, translated(report, REPORT, '.'))
    }
}

class BezelTest {
    @Test
    fun theMonitorFillsTheHeightAndThePictureStays4By3() {
        val bezel = Bezel.fit(2000f, 900f)!!
        assertEquals(4f / 3f, bezel.screen.width / bezel.screen.height, 0.001f)
        assertEquals(1000f, bezel.screen.center.x, 0.1f)
        assertEquals(900f, bezel.cabinet.height, 0.1f)
        assertEquals(true, bezel.cabinet.left >= 0f && bezel.cabinet.right <= 2000f)
        // no room on the sides of a 4:3 screen: the picture alone
        assertEquals(null, Bezel.fit(1200f, 1000f))
    }

    @Test
    fun itIsAnOptionAndIsKept() {
        assertEquals(false, Settings().bezel)
        assertEquals(true, Settings.fromPrefsJson(Settings(bezel = true).toPrefsJson())!!.bezel)
        // (the settings of a version before)
        assertEquals(false, Settings.fromPrefsJson(Settings().toPrefsJson().replace("\"bezel\"", "\"before\""))!!.bezel)
    }
}

class BuiltTest {
    @Test
    fun aBuildHasTheNameOfAVersionOnlyWithItsTag() {
        val commit = BuildConfig.COMMIT
        assertEquals(commit, true, commit.isEmpty() || Regex("[0-9a-f]{40}").matches(commit))
        val name = BuildConfig.TAG.ifEmpty { commit.take(8).ifEmpty { "unknown build" } }
        assertEquals(name, BuildConfig.VERSION_NAME)
    }
}

class GamesTest {
    private val games = Games.parse(java.io.File("../../games/list/games.json").readText())

    @Test
    fun theListIsWhole() {
        assertEquals(100, games.all.size)
        assertEquals(100, games.all.map { it.id }.toSet().size)
        val names = games.all.flatMap { it.names }
        assertEquals("a name for two games", names.toSet().size, names.size)
        val sources = java.io.File("../../games")
        for (game in games.all) {
            assert(game.files.isNotEmpty()) { game.title }
            assert(java.io.File(sources, "${game.id}.csl").isFile) { "${game.title}: no script" }
            assert(java.io.File(sources, "pictures/${game.id}.webp").isFile) { "${game.title}: no picture" }
        }
        // (nothing of a game that left the list)
        val ids = games.all.map { it.id }.toSet()
        assertEquals(emptyList<String>(), sources.listFiles().orEmpty().filter { it.extension == "csl" && it.nameWithoutExtension !in ids }.map { it.name })
    }

    @Test
    fun aGameIsKnownByItsTitleOrItsFile() {
        assertEquals("barbarian", games.find("Barbarian: The Ultimate Warrior", "x.dsk")?.id)
        assertEquals("barbarian-ii", games.find("Barbarian II", "x.dsk")?.id)
        assertEquals("gryzor", games.find("?", "Gryzor (UK) (1987) [Original].dsk")?.id)
        assertEquals("north-south", games.find("North and South", "x.zip")?.id)
        assertEquals("la-abadia-del-crimen", games.find("Abadia del Crimen, La", "x.zip")?.id)
        assertEquals(null, games.find("Batman Forever", "batman_forever.dsk"))
    }

    @Test
    fun gamesNotInTheLibraryAreOffered() {
        val root = java.nio.file.Files.createTempDirectory("library").toFile()
        val library = Library(root)
        val today = games.offered(emptyList(), 1)
        assertEquals(12, today.size)
        assertEquals(today, games.offered(emptyList(), 1))
        assert(today != games.offered(emptyList(), 2))
        val title = today.first().entry.title
        library.add("x.dsk", byteArrayOf(1), about = About(title, watched = false))
        assert(games.offered(library.programs(), 1).none { it.entry.title == title })
        root.deleteRecursively()
    }

    @Test
    fun theStickHoldsTheKeysOfAGameWithoutJoystick() {
        // (the keys each game was seen to answer)
        val renegade = games.withId("target-renegade")!!
        assertEquals(setOf(37), renegade.held(Joystick.LEFT))
        assertEquals(setOf(36, 47), renegade.held(Joystick.RIGHT or Joystick.FIRE2))
        val roland = games.withId("roland-in-the-caves")!!
        assertEquals(setOf(8), roland.held(Joystick.LEFT))
        assertEquals(setOf(1, 22), roland.held(Joystick.RIGHT or Joystick.FIRE2))
        assertEquals(setOf(71), roland.held(Joystick.FIRE1))
    }

    @Test
    fun theKeysOfTheTrainersAreThoseOfTheEnglishKeyboard() {
        // (the firmware's numbers, which the trainers were tried with)
        val numbers = mapOf(
            "Y" to 43, "N" to 46, "O" to 34, "E" to 58, "1" to 64, "2" to 65, "3" to 57, "4" to 56, "5" to 49, "6" to 48,
            "7" to 41, "8" to 40, "9" to 33, "0" to 32, "f1" to 13, "f2" to 14, "RETURN" to 18, "ESC" to 66, "CLR" to 16, "TAB" to 68, "COPY" to 9,
        )
        val seen = mutableSetOf<String>()
        for (game in games.all) for ((label, number) in game.keys) numbers[label]?.let {
            assertEquals("${game.title}: $label", it, number)
            seen += label
        }
        assertEquals(numbers.keys, seen)
        assertEquals(listOf("Y", "N", "1", "2", "3", "4"), games.withId("green-beret")!!.keys.map { it.first })
        // (a French phone makes a French CPC, where the key of 1 writes &)
        val french = Settings()
        assertEquals("fr", french.language(Locale.FRANCE))
        assertEquals("en", french.tried(true).language(Locale.FRANCE))
        assertEquals("fr", french.tried(false).language(Locale.FRANCE))
    }

    @Test
    fun whatAProgramRunsOnIsNotTheUsersChoice() {
        val chosen = Settings(ram = "576")
        // a game of the list, English, on a 464: PlayCity plugged in while it runs
        val runs = chosen.withModel("464").tried(true)
        val after = chosen.choosing(runs, runs.copy(playcity = true, audio = false))
        assertEquals(chosen.copy(playcity = true, audio = false), after)
        // a program saved with an M4, the language chosen while it runs
        val saved = chosen.copy(m4 = true, unidos = true)
        assertEquals(chosen.copy(languageChoice = "es"), chosen.choosing(saved, saved.copy(languageChoice = "es")))
        assertEquals(chosen.copy(m4 = false), chosen.copy(m4 = true).choosing(saved, saved.copy(m4 = false)))
        // the monitor kept stays so the next time
        assertEquals(listOf(false, true), listOf(Settings(), Settings(keepMonitor = true)).map { Settings.fromPrefsJson(it.toPrefsJson())!!.keepMonitor })
    }

    @Test
    fun aDemoNamedAsAGameIsNotIt() {
        val program = Program(java.io.File("x"), "gryzor.dsk", "Gryzor", 0)
        assertEquals("gryzor", games.of(program)!!.id)
        assertEquals("gryzor", games.of(program.copy(game = true))!!.id)
        assertEquals(null, games.of(program.copy(game = false)))
    }

    @Test
    fun aGamePlayedLeavesTheOthersOffered() {
        val before = games.offered(emptyList(), 3).map { it.entry.title }
        val after = games.offered(listOf(Program(java.io.File("x"), "x.dsk", before[4], 0)), 3).map { it.entry.title }
        assertEquals(before - before[4], after.dropLast(1))
    }

    @Test
    fun theKeysOfEveryGameHaveRoom() {
        for (game in games.all) for ((layout, landscape) in listOf(ControlLayout.LANDSCAPE to true, ControlLayout.PORTRAIT to false)) {
            val spots = game.on(layout, landscape).keys.map { it.spot }
            assert(spots.all { it.x in 0f..1f && it.y in 0f..1f }) { game.title }
            // a phone of 400 by 850 dp, whose keys are 52 dp wide
            val (width, height) = if (landscape) 850f to 400f else 400f to 850f
            for ((i, a) in spots.withIndex()) for (b in spots.drop(i + 1)) {
                val apart = maxOf(Math.abs(a.x - b.x) * width, Math.abs(a.y - b.y) * height)
                assert(apart >= 52 * (a.scale + b.scale) / 2 - 1) { "${game.title}, landscape $landscape: $apart" }
            }
        }
    }

    @Test
    fun theSoundsBesideTheCpcAreTurnedOff() {
        val engine = org.json.JSONObject(Settings(driveSounds = false).toEngineJson(Locale.US))
        assertEquals(listOf(false, true), listOf("driveSounds", "keyboardSounds").map(engine::getBoolean))
        val kept = Settings.fromPrefsJson(Settings(driveSounds = false, keyboardSounds = false).toPrefsJson())!!
        assertEquals(listOf(false, false), listOf(kept.driveSounds, kept.keyboardSounds))
        assertEquals(false, Settings().requiresRestart(Settings(driveSounds = false, keyboardSounds = false), Locale.US))
    }

    @Test
    fun theListIsSearched() {
        assertEquals(listOf("barbarian", "barbarian-ii"), games.search(" barbar").map { it.id })
        assert(games.search("ocean").size > 5)
        assertEquals(100, games.search("").size)
        val sheet = games.withId("north-south")!!.sheet
        assertEquals(2, sheet.links.size)
        assertEquals("https://raw.githubusercontent.com/rgiot/bemu/master/games/pictures/north-south.webp", sheet.screenshot)
    }

    @Test
    fun aGameBringsItsKeysAndHoldsThemForTheStick() {
        val game = Games.parse(
            """{"games": [{"title": "A", "id": "a", "keys": ["1", "J"], "stick": {"left": "O", "right": "P", "fire": "Space"}}]}""",
        ).all.single()
        for ((layout, landscape) in listOf(ControlLayout.LANDSCAPE to true, ControlLayout.PORTRAIT to false)) {
            val placed = game.on(layout, landscape)
            assertEquals(layout.keys.size + 2, placed.keys.size)
            // (not twice, if the user has one already)
            assertEquals(placed.keys.size, game.on(placed, landscape).keys.size)
        }
        assertEquals(2, game.held(Joystick.LEFT or Joystick.FIRE2).size)
        assertEquals(emptySet<Int>(), game.held(Joystick.UP))
    }
}
