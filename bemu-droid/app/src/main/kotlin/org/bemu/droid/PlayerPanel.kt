package org.bemu.droid

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** What the panel's tiles do: the activity's. */
interface PanelActions {
    fun resume()
    fun save()
    fun load()
    fun showKeyboard()
    fun fastForward()
    /** The last two minutes, to play on from a moment of them. */
    fun rewind()
    fun discs()
    fun editControls()
    /** The joystick on the screen or not, for the program running. */
    fun showJoystick(shown: Boolean)
    fun sharePicture()
    /** The CPC filmed from now on; if it is already, the film ended and given to another app. */
    fun film()
    /** The next demo of those shown one after the other. */
    fun nextDemo()
    /** The one shown stays: no other follows. */
    fun keepDemo()
    fun reset()
    fun settings()
    /** To the home screen, the program kept as it is. */
    fun home()
    fun apply(settings: Settings)
}

/**
 * The panel over the game, the CPC paused behind it: everything there is to do with the program
 * running ([program]: its name). [discs]: the drive has a use
 * (a cartridge or a snapshot has no disc). [joystick]: the one of the screen is shown. [filmed]: a
 * video is being made. [show]: demos are shown one after the other.
 */
@Composable
fun PlayerPanel(
    program: String?,
    discs: Boolean,
    joystick: Boolean,
    settings: Settings,
    actions: PanelActions,
    filmed: Boolean = false,
    show: Boolean = false,
) {
    /** A change that restarts the CPC, until it is confirmed. */
    var restart by remember { mutableStateOf<(() -> Unit)?>(null) }
    fun apply(new: Settings) {
        if (new.requiresRestart(settings)) restart = { actions.apply(new) } else actions.apply(new)
    }
    Box(
        Modifier
            .fillMaxSize()
            .background(Color(0xAA000000))
            // a touch beside the panel goes back to the game
            .clickable(remember { MutableInteractionSource() }, indication = null, onClick = actions::resume)
            .safeDrawingPadding()
            .padding(12.dp),
        contentAlignment = Alignment.Center,
    ) {
        Surface(
            // (its own touches are not for what is behind)
            Modifier.widthIn(max = 620.dp).clickable(remember { MutableInteractionSource() }, indication = null) {},
            shape = RoundedCornerShape(20.dp),
            color = MaterialTheme.colorScheme.surface,
        ) {
            Column(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) {
                Text(
                    program ?: stringResource(R.string.no_program),
                    style = MaterialTheme.typography.titleLarge,
                    color = MaterialTheme.colorScheme.onSurface,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                FlowRow(
                    Modifier.fillMaxWidth().padding(vertical = 12.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                    maxItemsInEachRow = 4,
                ) {
                    val tile = Modifier.weight(1f).widthIn(min = 76.dp)
                    Tile(R.string.resume, tile, main = true, onClick = actions::resume)
                    if (show) {
                        Tile(R.string.next_demo, tile, onClick = actions::nextDemo)
                        Tile(R.string.keep_demo, tile, onClick = actions::keepDemo)
                    }
                    if (program != null) {
                        Tile(R.string.save, tile, onClick = actions::save)
                        Tile(R.string.load, tile, onClick = actions::load)
                    }
                    Tile(R.string.keyboard, tile, onClick = actions::showKeyboard)
                    Tile(R.string.fast_forward, tile, onClick = actions::fastForward)
                    Tile(R.string.rewind, tile, onClick = actions::rewind)
                    if (discs) Tile(R.string.discs, tile, onClick = actions::discs)
                    Tile(if (joystick) R.string.joystick_hide else R.string.joystick_show, tile) { actions.showJoystick(!joystick) }
                    if (joystick) Tile(R.string.controls_edit, tile, onClick = actions::editControls)
                    Tile(R.string.screenshot, tile, onClick = actions::sharePicture)
                    Tile(if (filmed) R.string.film_stop else R.string.film, tile, onClick = actions::film)
                    Tile(R.string.reset, tile, onClick = { restart = actions::reset })
                    Tile(R.string.settings, tile, onClick = actions::settings)
                    Tile(R.string.home, tile, onClick = actions::home)
                }
                MachineChoices(settings, ::apply)
                if (program != null) {
                    Text(
                        stringResource(R.string.machine_kept),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Choice(stringResource(R.string.monitor), monitorChoices(), settings.monitor) {
                    apply(settings.copy(monitor = it))
                }
                if (settings.monitor != "raw") {
                    Toggle(stringResource(R.string.bezel), settings.bezel) { apply(settings.copy(bezel = it)) }
                }
            }
        }
    }
    restart?.let { confirmed ->
        RestartDialog(
            onRestart = {
                restart = null
                confirmed()
            },
            onDismiss = { restart = null },
        )
    }
}

@Composable
private fun Tile(label: Int, modifier: Modifier, main: Boolean = false, onClick: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Box(
        modifier
            .heightIn(min = 56.dp)
            .background(if (main) colors.primary else colors.surfaceContainerHigh, RoundedCornerShape(14.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 6.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            stringResource(label),
            color = if (main) colors.onPrimary else colors.onSurface,
            style = MaterialTheme.typography.labelLarge,
            fontWeight = if (main) FontWeight.Bold else FontWeight.Medium,
            textAlign = TextAlign.Center,
        )
    }
}
