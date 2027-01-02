package org.bemu.droid

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Handler
import android.os.Looper
import androidx.core.content.ContextCompat

/**
 * The phone's sound, taken while the CPC plays and given back after. [onLost]: another app takes it
 * (a call, music), or the headphones are unplugged; not for a notification, which Android plays
 * over the CPC turned down.
 */
class SoundFocus(private val context: Context, private val onLost: () -> Unit) {
    private val manager = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private var held = false

    private val request = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
        .setAudioAttributes(
            AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_GAME).setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build(),
        )
        .setOnAudioFocusChangeListener(
            { change -> if (change == AudioManager.AUDIOFOCUS_LOSS || change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) lost() },
            Handler(Looper.getMainLooper()),
        )
        .build()

    private val unplugged = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = lost()
    }

    private fun lost() {
        if (held) onLost()
    }

    /** The sound taken, or given back. */
    fun hold(wanted: Boolean) {
        if (held == wanted) return
        held = wanted
        if (wanted) {
            manager.requestAudioFocus(request)
            ContextCompat.registerReceiver(
                context, unplugged, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY), ContextCompat.RECEIVER_NOT_EXPORTED,
            )
        } else {
            context.unregisterReceiver(unplugged)
            manager.abandonAudioFocusRequest(request)
        }
    }
}
