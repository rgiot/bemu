package org.bemu.droid

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp

/**
 * The settings, a screen of their own. What can change while the CPC runs is applied when touched
 * ([onApply]); what needs a restart waits for the button that says so, and is forgotten otherwise.
 */
@Composable
fun SettingsScreen(
    applied: Settings,
    onApply: (Settings) -> Unit,
    onLicences: () -> Unit,
    onDiagnostics: () -> Unit,
    onClose: () -> Unit,
    backup: BackupActions? = null,
) {
    var s by remember { mutableStateOf(applied) }
    fun change(new: Settings) {
        s = new
        // (with a restart waiting, all goes together)
        if (!new.requiresRestart(applied)) onApply(new)
    }
    BackHandler(onBack = onClose)
    Column(
        Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background).safeDrawingPadding(),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = onClose) { Text("‹ " + stringResource(R.string.back)) }
            Text(
                stringResource(R.string.settings),
                style = MaterialTheme.typography.titleLarge,
                color = MaterialTheme.colorScheme.onBackground,
            )
        }
        Column(
            Modifier.weight(1f).widthIn(max = 640.dp).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp),
        ) {
            Section(R.string.section_display) {
                Choice(stringResource(R.string.monitor), monitorChoices(), s.monitor) { change(s.copy(monitor = it)) }
                if (s.monitor != "raw") Toggle(stringResource(R.string.bezel), s.bezel) { change(s.copy(bezel = it)) }
                Choice(
                    stringResource(R.string.orientation),
                    listOf(
                        "auto" to stringResource(R.string.orientation_auto),
                        "landscape" to stringResource(R.string.orientation_landscape),
                        "portrait" to stringResource(R.string.orientation_portrait),
                    ),
                    s.orientation,
                ) { change(s.copy(orientation = it)) }
            }
            Section(R.string.section_sound) {
                Toggle(stringResource(R.string.sound), s.audio) { change(s.copy(audio = it)) }
                if (s.audio) {
                    Toggle(stringResource(R.string.drive_sounds), s.driveSounds) { change(s.copy(driveSounds = it)) }
                    Toggle(stringResource(R.string.keyboard_sounds), s.keyboardSounds) { change(s.copy(keyboardSounds = it)) }
                }
                Toggle(stringResource(R.string.autorun), s.autorun) { change(s.copy(autorun = it)) }
                Toggle(stringResource(R.string.hurry), s.hurry) { change(s.copy(hurry = it)) }
                Toggle(stringResource(R.string.offer), s.offer) { change(s.copy(offer = it)) }
                if (s.offer) {
                    Choice(
                        stringResource(R.string.show_minutes),
                        Settings.SHOWN.map { it.toString() to stringResource(R.string.minutes, it) },
                        s.showMinutes.toString(),
                    ) { change(s.copy(showMinutes = it.toInt())) }
                }
            }
            Section(R.string.section_controls) {
                Toggle(stringResource(R.string.touch_joystick), s.joystick) { change(s.copy(joystick = it)) }
                Toggle(stringResource(R.string.vibrate), s.vibrate) { change(s.copy(vibrate = it)) }
            }
            Section(R.string.section_machine) {
                MachineChoices(s, ::change)
            }
            backup?.let {
                Section(R.string.your_programs) {
                    Text(stringResource(R.string.backup_hint), color = MaterialTheme.colorScheme.onSurfaceVariant)
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        TextButton(onClick = it.write, enabled = !it.busy) { Text(stringResource(R.string.backup_write)) }
                        TextButton(onClick = it.read, enabled = !it.busy) { Text(stringResource(R.string.backup_read)) }
                        if (it.busy) CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                    }
                }
            }
            Section(R.string.section_advanced) {
                Choice(
                    stringResource(R.string.rom_language),
                    listOf(
                        Settings.AUTO to stringResource(R.string.language_auto),
                        "en" to "English (QWERTY)",
                        "fr" to "Français (AZERTY)",
                        "es" to "Español (ñ)",
                        "dk" to "Dansk (æ, ø, å)",
                    ),
                    s.languageChoice,
                ) { change(s.copy(languageChoice = it)) }
                Choice(
                    stringResource(R.string.finger),
                    listOf(
                        "none" to stringResource(R.string.finger_none),
                        "kempston" to stringResource(R.string.finger_kempston),
                        "amx" to stringResource(R.string.finger_amx),
                        "gunstick" to stringResource(R.string.finger_gunstick),
                    ),
                    s.mouse,
                ) { change(s.copy(mouse = it)) }
                Text(
                    stringResource(R.string.extensions),
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(top = 8.dp),
                )
                Toggle(stringResource(R.string.m4), s.m4) { change(s.copy(m4 = it)) }
                Toggle(stringResource(R.string.m4_wifi), s.m4Wifi) { change(s.copy(m4Wifi = it)) }
                Toggle(stringResource(R.string.rulezcharge), s.rulezcharge) { change(s.copy(rulezcharge = it)) }
                Toggle(stringResource(R.string.unidos), s.unidos) { change(s.copy(unidos = it)) }
                Toggle(stringResource(R.string.playcity), s.playcity) { change(s.copy(playcity = it)) }
                Toggle(stringResource(R.string.show_speed), s.speed) { change(s.copy(speed = it)) }
                TextButton(onClick = onDiagnostics) { Text(stringResource(R.string.diagnostics)) }
                TextButton(onClick = onLicences) { Text(stringResource(R.string.licences)) }
            }
            Section(R.string.section_about) { About() }
        }
        if (s.requiresRestart(applied)) {
            HorizontalDivider()
            Row(
                Modifier.widthIn(max = 640.dp).fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    stringResource(R.string.restart_waiting),
                    Modifier.weight(1f).padding(end = 12.dp),
                    color = MaterialTheme.colorScheme.onBackground,
                )
                TextButton(onClick = { s = applied }) { Text(stringResource(R.string.cancel)) }
                Button(onClick = { onApply(s) }) { Text(stringResource(R.string.restart)) }
            }
        }
    }
}

/** The library and the settings to a file, and back; [busy]: it is being done. */
class BackupActions(val busy: Boolean, val write: () -> Unit, val read: () -> Unit)

/** The commit this is, a link to it, after its version if it is one. */
@Composable
private fun About() {
    val page = LocalUriHandler.current
    val commit = BuildConfig.COMMIT
    if (BuildConfig.TAG.isNotEmpty()) Text(stringResource(R.string.version, BuildConfig.TAG))
    if (commit.isEmpty()) return Text(stringResource(R.string.commit_unknown))
    TextButton(onClick = { page.openUri("https://github.com/rgiot/bemu/commit/$commit") }) {
        Text(stringResource(R.string.commit, commit.take(8)))
    }
}

@Composable
private fun Section(title: Int, content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxWidth().padding(bottom = 16.dp)) {
        Text(
            stringResource(title),
            style = MaterialTheme.typography.titleMedium,
            color = MaterialTheme.colorScheme.primary,
            modifier = Modifier.padding(top = 12.dp),
        )
        content()
    }
}
