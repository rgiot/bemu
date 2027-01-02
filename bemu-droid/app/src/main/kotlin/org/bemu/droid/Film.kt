package org.bemu.droid

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.MediaMuxer
import android.os.Build
import android.os.SystemClock
import android.util.Log
import java.io.File
import java.nio.ByteBuffer
import kotlin.concurrent.thread

/**
 * The CPC of [handle] filmed in [file], an MP4, from now until [stop]: its picture without the monitor and
 * its sound, once the phone's encoders are ready, at a CPC's speed whatever the phone's (rust/src/film.rs). [onEnd]: the film is whole (true),
 * or there is none; called on a thread of its own.
 */
class Film(private val handle: Long, val file: File, private val onEnd: (Film, Boolean) -> Unit) {
    /** How long it is so far. */
    @Volatile
    var seconds = 0
        private set

    private val film = Native.filmStart(handle)

    init {
        thread(name = "bemu-film") {
            val whole = try {
                film != 0L && make()
            } catch (e: Exception) {
                Log.w("bemu", "no film: $e")
                false
            } finally {
                Native.filmFree(film)
            }
            if (!whole) file.delete()
            onEnd(this, whole)
        }
    }

    /** No more of it: [onEnd] follows, what was filmed being encoded first. */
    fun stop() = Native.filmStop(handle)

    private fun make(): Boolean {
        file.parentFile?.mkdirs()
        // (under its name once it is whole)
        val part = File(file.path + ".part")
        val asked = SystemClock.elapsedRealtime()
        val muxer = MediaMuxer(part.path, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
        val tracks = mutableListOf<Track>()
        try {
            val (video, width, height) = video()
            val picture = Track(video).also(tracks::add)
            val sound = Track(sound()).also(tracks::add)
            val both = Muxing(muxer, tracks)
            // (the encoders take their time to start: the film is what follows, not a part of what was before)
            do {
                val before = Native.filmNext(film, 0)
            } while (before >= 0)
            Log.i("bemu", "filming, the encoders ready after ${SystemClock.elapsedRealtime() - asked} ms")
            var start = -1L
            var made = 0L
            var pictures = 0
            var shots = 0
            var heard = 0L
            var end = 0L
            while (true) {
                val at = Native.filmNext(film, WAIT)
                if (at == OVER) break
                if (at >= 0) {
                    if (start < 0) start = at
                    val time = at - start
                    shots++
                    heard += sound.hear(Native.filmSound(film), heard, both)
                    // (an encoder late for a moment is waited for, the next pictures wait too: rust/src/film.rs)
                    val input = if (Native.filmHasPicture(film)) picture.input(both, LATE) ?: -1 else -1
                    if (input >= 0) {
                        paint(video, input, width, height)
                        video.queueInputBuffer(input, 0, width * height * 3 / 2, time, 0)
                        pictures++
                        if (pictures == MANY) made = SystemClock.elapsedRealtime()
                        end = time + PICTURE
                    }
                    seconds = (time / 1_000_000).toInt()
                    if (seconds >= LONGEST) break
                }
                both.drain()
            }
            if (pictures == 0) return false
            if (made > 0) Log.i("bemu", "filming: $MANY pictures after ${made - asked} ms")
            // (no time goes back, whatever an encoder makes of the last one)
            picture.end(end, both)
            sound.end(heard * 1_000_000 / RATE, both)
            both.finish()
            check(part.renameTo(file)) { "${file.name} cannot be written" }
            // (the CI's smoke test reads it: bemu-droid/tests/smoke.sh)
            Log.i("bemu", "film: $seconds s, $pictures pictures of $width x $height for $shots frames by ${video.name}, ${heard / RATE} s of sound, ${file.length()} bytes")
            return true
        } finally {
            tracks.forEach { it.codec.release() }
            muxer.release()
            part.delete()
        }
    }

    private fun paint(codec: MediaCodec, input: Int, width: Int, height: Int) {
        val (y, u, v) = checkNotNull(codec.getInputImage(input)) { "no picture to paint" }.planes
        Native.filmPaint(film, width, height, y.buffer, y.rowStride, u.buffer, u.rowStride, u.pixelStride, v.buffer, v.rowStride, v.pixelStride)
    }

    /** The encoder of the picture, at the biggest size the phone makes in time: 4 by 3, one or two pixels for each of the CPC's. */
    private fun video(): Triple<MediaCodec, Int, Int> {
        for ((width, height, rate) in listOf(Triple(1536, 1152, 6_000_000), Triple(768, 576, 2_500_000))) {
            val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height).apply {
                setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible)
                setInteger(MediaFormat.KEY_BIT_RATE, rate)
                setInteger(MediaFormat.KEY_FRAME_RATE, 50)
                setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 2)
                setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709)
                setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)
                setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
            }
            encoder(format) { width <= SMALL_WIDTH || keepsUp(it, width, height) }?.let { return Triple(it, width, height) }
        }
        error("no encoder of pictures")
    }

    /** Whether an encoder makes 50 pictures of this size a second: one of the phone's chips, that says so. */
    private fun keepsUp(codec: MediaCodec, width: Int, height: Int): Boolean {
        val info = codec.codecInfo
        val chip = if (Build.VERSION.SDK_INT >= 29) info.isHardwareAccelerated else SOFTWARE.none(info.name::startsWith)
        return chip && info.getCapabilitiesForType(MediaFormat.MIMETYPE_VIDEO_AVC).videoCapabilities.areSizeAndRateSupported(width, height, 50.0)
    }

    private fun sound(): MediaCodec {
        val format = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, RATE, 2).apply {
            setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC)
            setInteger(MediaFormat.KEY_BIT_RATE, 160_000)
        }
        return encoder(format) ?: error("no encoder of sound")
    }

    /** An encoder that makes [format], and that is [good] enough, started; null: the phone has none. */
    private fun encoder(format: MediaFormat, good: (MediaCodec) -> Boolean = { true }): MediaCodec? {
        val codec = MediaCodec.createEncoderByType(checkNotNull(format.getString(MediaFormat.KEY_MIME)))
        return try {
            check(good(codec)) { "${codec.name} is too slow" }
            codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            codec.start()
            codec
        } catch (e: Exception) {
            Log.w("bemu", "$format: $e")
            codec.release()
            null
        }
    }

    /** What an encoder makes, until the file takes it. */
    private class Track(val codec: MediaCodec) {
        var format: MediaFormat? = null
        var index = -1
        var over = false
        val waiting = ArrayDeque<Pair<ByteBuffer, MediaCodec.BufferInfo>>()

        /** [sound] to encode, after [before] samples for each ear; how many it is. */
        fun hear(sound: ByteArray, before: Long, both: Muxing): Long {
            var at = 0
            while (at < sound.size) {
                val input = input(both)
                val buffer = checkNotNull(codec.getInputBuffer(input))
                val size = minOf(buffer.remaining(), sound.size - at) / FRAME * FRAME
                buffer.put(sound, at, size)
                codec.queueInputBuffer(input, 0, size, (before + at / FRAME) * 1_000_000 / RATE, 0)
                at += size
            }
            return (sound.size / FRAME).toLong()
        }

        /** Nothing more, at [time]. */
        fun end(time: Long, both: Muxing) = codec.queueInputBuffer(input(both), 0, 0, time, MediaCodec.BUFFER_FLAG_END_OF_STREAM)

        /** A buffer to fill, once there is one: what is encoded is taken meanwhile. */
        private fun input(both: Muxing): Int = input(both, TRIES) ?: error("the encoder takes nothing more")

        /** The same, or null after so many [tries]. */
        fun input(both: Muxing, tries: Int): Int? {
            repeat(tries) {
                codec.dequeueInputBuffer(WAIT * 1000L).let { if (it >= 0) return it }
                both.drain()
            }
            return null
        }
    }

    /** The tracks written in the file, which starts once it knows both. */
    private class Muxing(private val muxer: MediaMuxer, private val tracks: List<Track>) {
        private var started = false

        fun drain() {
            tracks.forEach(::take)
            if (!started && tracks.all { it.format != null }) {
                tracks.forEach { it.index = muxer.addTrack(checkNotNull(it.format)) }
                muxer.start()
                started = true
            }
            if (started) {
                for (track in tracks) {
                    while (true) {
                        val (bytes, info) = track.waiting.removeFirstOrNull() ?: break
                        muxer.writeSampleData(track.index, bytes, info)
                    }
                }
            }
        }

        private fun take(track: Track) {
            val info = MediaCodec.BufferInfo()
            while (!track.over) {
                val output = track.codec.dequeueOutputBuffer(info, 0)
                if (output == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) track.format = track.codec.outputFormat
                if (output == MediaCodec.INFO_TRY_AGAIN_LATER) return
                if (output < 0) continue
                // (the configuration is in the format already)
                if (info.size > 0 && info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG == 0) {
                    val made = checkNotNull(track.codec.getOutputBuffer(output))
                    made.position(info.offset).limit(info.offset + info.size)
                    val bytes = ByteBuffer.allocate(info.size).put(made).apply { flip() }
                    val flags = info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM.inv()
                    track.waiting += bytes to MediaCodec.BufferInfo().apply { set(0, info.size, info.presentationTimeUs, flags) }
                }
                track.codec.releaseOutputBuffer(output, false)
                if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) track.over = true
            }
        }

        /** The end of both, told to their encoders, reached. */
        fun finish() {
            repeat(TRIES) {
                drain()
                if (tracks.all { it.over }) {
                    check(started) { "nothing was encoded" }
                    return muxer.stop()
                }
                Thread.sleep(WAIT.toLong())
            }
            error("the encoders do not end")
        }
    }

    companion object {
        /** The longest film, in seconds: it is to be sent to someone. */
        const val LONGEST = 300

        /** Of the sound: for a second, and the bytes of both ears. */
        private const val RATE = 48_000
        private const val FRAME = 4

        /** A picture that any encoder is fast enough for; and the names of those that are programs, before Android 10. */
        private const val SMALL_WIDTH = 768
        private val SOFTWARE = listOf("OMX.google.", "c2.android.")

        /** How long a picture lasts, in microseconds. */
        private const val PICTURE = 19_968L

        /** How long something is waited for at once, in milliseconds, and how many times. */
        private const val WAIT = 20
        private const val TRIES = 500
        private const val LATE = 10

        /** How many pictures the log tells the time of. */
        private const val MANY = 20

        /** What [Native.filmNext] says of a film that is over. */
        private const val OVER = -1L

        /** [seconds] as 1:05. */
        fun length(seconds: Int) = "%d:%02d".format(java.util.Locale.ROOT, seconds / 60, seconds % 60)
    }
}
