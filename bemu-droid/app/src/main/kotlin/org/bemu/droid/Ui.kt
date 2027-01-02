package org.bemu.droid

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp

/** The app's colours: dark, so that the picture is the brightest thing there is. */
val BEMU_COLORS = darkColorScheme(
    primary = Color(0xFFFFD24D),
    onPrimary = Color(0xFF201A00),
    secondaryContainer = Color(0xFF4A3F12),
    onSecondaryContainer = Color(0xFFFFE8A0),
    background = Color(0xFF121218),
    surface = Color(0xFF121218),
    surfaceContainerHigh = Color(0xFF23232D),
)

/** A setting that is on or off: the whole line answers. */
@Composable
fun Toggle(label: String, checked: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .toggleable(checked, role = Role.Switch, onValueChange = onChange)
            .padding(vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, Modifier.weight(1f).padding(end = 12.dp), color = MaterialTheme.colorScheme.onSurface)
        Switch(checked = checked, onCheckedChange = null)
    }
}

/** A setting among a few. */
@Composable
fun Choice(title: String, choices: List<Pair<String, String>>, chosen: String, onChoose: (String) -> Unit) {
    Text(
        title,
        style = MaterialTheme.typography.labelLarge,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(top = 8.dp),
    )
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        choices.forEach { (value, label) ->
            FilterChip(selected = value == chosen, onClick = { onChoose(value) }, label = { Text(label) })
        }
    }
}

@Composable
fun monitorChoices() = listOf(
    "ctm" to stringResource(R.string.monitor_ctm),
    "gt65" to stringResource(R.string.monitor_gt65),
    "mm12" to stringResource(R.string.monitor_mm12),
    "raw" to stringResource(R.string.monitor_raw),
)

/** The model, the CRTC and the RAM of the CPC. */
@Composable
fun MachineChoices(settings: Settings, change: (Settings) -> Unit) {
    Choice(stringResource(R.string.model), Settings.MODELS.map { it to modelName(it) }, settings.model) { change(settings.withModel(it)) }
    Choice(stringResource(R.string.crtc), crtcChoices(), settings.crtc) { change(settings.withCrtc(it)) }
    if (settings.model != "gx4000") {
        Choice(stringResource(R.string.ram), ramChoices(), settings.ram) { change(settings.copy(ram = it)) }
    }
}

@Composable
private fun ramChoices() = Settings.RAMS.map {
    it to when (it) {
        Settings.AUTO -> stringResource(R.string.ram_auto)
        "4160" -> stringResource(R.string.megabytes, 4)
        else -> stringResource(R.string.kilobytes, it.toInt())
    }
}

@Composable
private fun crtcChoices() = Settings.CRTCS.map {
    it to when (it) {
        Settings.AUTO -> stringResource(R.string.crtc_auto)
        "1" -> "1A"
        else -> it
    }
}

fun modelName(model: String) = when (model) {
    "6128plus" -> "6128 Plus"
    "464plus" -> "464 Plus"
    "gx4000" -> "GX4000"
    else -> model
}

/** Asked before a change that restarts the CPC. */
@Composable
fun RestartDialog(onRestart: () -> Unit, onDismiss: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.restart_title)) },
        text = { Text(stringResource(R.string.restart_text)) },
        confirmButton = { TextButton(onClick = onRestart) { Text(stringResource(R.string.restart)) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}
