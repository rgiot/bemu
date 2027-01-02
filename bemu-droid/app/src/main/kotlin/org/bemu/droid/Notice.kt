package org.bemu.droid

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

/** How long a notice stays. */
private const val NOTICE_MILLIS = 10_000L

/** [text] over the game, which goes on: gone by itself ([onEnd]), or once [action] is touched ([onAction]). */
@Composable
fun Notice(text: String, action: String, onEnd: () -> Unit, onAction: () -> Unit) {
    LaunchedEffect(text) {
        delay(NOTICE_MILLIS)
        onEnd()
    }
    Box(Modifier.fillMaxSize().safeDrawingPadding().padding(12.dp), contentAlignment = Alignment.TopCenter) {
        Row(
            Modifier.widthIn(max = 480.dp).background(Color(0xEE14141C), RoundedCornerShape(16.dp)).padding(start = 16.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(text, Modifier.weight(1f, fill = false).padding(vertical = 8.dp), color = Color.White, style = MaterialTheme.typography.bodyMedium)
            TextButton(onClick = {
                onEnd()
                onAction()
            }) { Text(action) }
        }
    }
}
