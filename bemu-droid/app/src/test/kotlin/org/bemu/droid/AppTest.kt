package org.bemu.droid

import org.junit.Assert.assertEquals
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
            setOf("model", "language", "display", "m4", "m4Wifi", "rulezcharge", "unidos", "playcity", "autorun", "audio", "mouse"),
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
        assertEquals("Game (disc 2).dsk in drive A", discMessage("ok:Game (disc 2).dsk", "%1\$s in drive A"))
        assertEquals("notes.txt: not a disc", discMessage("error:notes.txt: not a disc", "%1\$s in drive A"))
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
        assertEquals(chosen, own.withMachineOf(chosen))
    }
}
