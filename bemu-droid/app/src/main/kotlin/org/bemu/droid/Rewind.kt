package org.bemu.droid

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.withContext

/** The player goes back: by [back] steps, of the [steps] there are in the past kept ([Native.past]). */
data class Rewinding(val steps: Int, val back: Int = 0) {
    /** How many seconds ago the moment shown was. */
    val ago: Float get() = back * STEP

    fun to(back: Int) = copy(back = back.coerceIn(0, steps))

    companion object {
        /** The seconds of a step. */
        const val STEP = 0.5f

        /** None when there is nothing to go back to yet. */
        fun of(past: Float): Rewinding? = (past / STEP).toInt().takeIf { it > 0 }?.let(::Rewinding)
    }
}

/**
 * The last minutes under the finger, the CPC paused: the picture follows the slider ([show], off the
 * main thread; the moments passed while it works are skipped).
 */
@Composable
fun RewindBar(rewinding: Rewinding, onBack: (Int) -> Unit, show: (Rewinding) -> Unit, onPlay: () -> Unit, onCancel: () -> Unit) {
    val now by rememberUpdatedState(rewinding)
    val shown by rememberUpdatedState(show)
    LaunchedEffect(Unit) {
        snapshotFlow { now }.drop(1).conflate().collect { withContext(Dispatchers.IO) { shown(it) } }
    }
    Box(
        // (the touch controls behind are not for now)
        Modifier
            .fillMaxSize()
            .clickable(remember { MutableInteractionSource() }, indication = null) {}
            .safeDrawingPadding()
            .padding(12.dp),
        contentAlignment = Alignment.BottomCenter,
    ) {
        Column(
            Modifier
                .widthIn(max = 620.dp)
                .fillMaxWidth()
                .background(Color(0xDD14141C), RoundedCornerShape(20.dp))
                .padding(horizontal = 16.dp, vertical = 8.dp),
        ) {
            val numbers = LocalContext.current.resources.spoken()
            val ago = stringResource(R.string.seconds_ago, "%.1f".format(numbers, rewinding.ago))
            val what = stringResource(R.string.rewind)
            Slider(
                value = (rewinding.steps - rewinding.back).toFloat(),
                onValueChange = { onBack(rewinding.steps - Math.round(it)) },
                valueRange = 0f..rewinding.steps.toFloat(),
                modifier = Modifier.semantics {
                    contentDescription = what
                    stateDescription = ago
                },
            )
            Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                Text(ago, Modifier.weight(1f), color = Color.White, style = MaterialTheme.typography.bodyLarge)
                TextButton(onClick = onCancel) { Text(stringResource(R.string.cancel)) }
                Button(onClick = onPlay) { Text(stringResource(R.string.play_from_here)) }
            }
        }
    }
}
