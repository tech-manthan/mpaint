package dev.mpaint.mpaint

import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaPlayer
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * A sound for an animation: playing it with the phone's own player, its
 * length and loudness outline for a timeline, and its samples as AAC for
 * putting under a video. No codec ships with the app.
 */
internal object Sound {
    private const val TIMEOUT_US = 10_000L
    private var player: MediaPlayer? = null

    fun play(path: String, startMs: Int): Boolean {
        stop()
        return try {
            val p = MediaPlayer()
            p.setDataSource(path)
            p.prepare()
            p.seekTo(startMs.coerceAtLeast(0))
            p.start()
            player = p
            true
        } catch (e: Exception) {
            android.util.Log.e("mpaint", "sound did not play", e)
            stop()
            false
        }
    }

    fun stop() {
        val p = player ?: return
        player = null
        try {
            p.stop()
        } catch (_: Exception) {
        }
        p.release()
    }

    /** The first audio track of [path], selected on a new extractor. */
    private fun open(path: String): Pair<MediaExtractor, MediaFormat>? {
        val ex = MediaExtractor()
        try {
            ex.setDataSource(path)
        } catch (e: Exception) {
            ex.release()
            return null
        }
        for (i in 0 until ex.trackCount) {
            val f = ex.getTrackFormat(i)
            if (f.getString(MediaFormat.KEY_MIME)?.startsWith("audio/") == true) {
                ex.selectTrack(i)
                return ex to f
            }
        }
        ex.release()
        return null
    }

    /**
     * Decodes the sound, giving each block of 16-bit samples (interleaved)
     * to [onPcm] with its time in microseconds, its sample rate and its
     * channel count. Stops early when [onPcm] returns false.
     */
    private fun decode(path: String, onPcm: (ShortArray, Long, Int, Int) -> Boolean): Long {
        val (ex, format) = open(path) ?: return -1
        val mime = format.getString(MediaFormat.KEY_MIME) ?: return -1
        val duration = if (format.containsKey(MediaFormat.KEY_DURATION)) format.getLong(MediaFormat.KEY_DURATION) else 0L
        val codec = MediaCodec.createDecoderByType(mime)
        try {
            codec.configure(format, null, null, 0)
            codec.start()
            val info = MediaCodec.BufferInfo()
            var inputDone = false
            var rate = if (format.containsKey(MediaFormat.KEY_SAMPLE_RATE)) format.getInteger(MediaFormat.KEY_SAMPLE_RATE) else 44100
            var channels = if (format.containsKey(MediaFormat.KEY_CHANNEL_COUNT)) format.getInteger(MediaFormat.KEY_CHANNEL_COUNT) else 2
            var float = false
            var idle = 0
            while (true) {
                if (!inputDone) {
                    val i = codec.dequeueInputBuffer(TIMEOUT_US)
                    if (i >= 0) {
                        val buf = codec.getInputBuffer(i)
                        val size = if (buf == null) -1 else ex.readSampleData(buf, 0)
                        if (size < 0) {
                            codec.queueInputBuffer(i, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                            inputDone = true
                        } else {
                            codec.queueInputBuffer(i, 0, size, ex.sampleTime, 0)
                            ex.advance()
                        }
                    }
                }
                val o = codec.dequeueOutputBuffer(info, TIMEOUT_US)
                if (o == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    val f = codec.outputFormat
                    if (f.containsKey(MediaFormat.KEY_SAMPLE_RATE)) rate = f.getInteger(MediaFormat.KEY_SAMPLE_RATE)
                    if (f.containsKey(MediaFormat.KEY_CHANNEL_COUNT)) channels = f.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
                    float = f.containsKey(MediaFormat.KEY_PCM_ENCODING) &&
                        f.getInteger(MediaFormat.KEY_PCM_ENCODING) == AudioFormat.ENCODING_PCM_FLOAT
                } else if (o >= 0) {
                    idle = 0
                    val buf = codec.getOutputBuffer(o)
                    var keepGoing = true
                    if (buf != null && info.size > 0) {
                        buf.position(info.offset)
                        buf.limit(info.offset + info.size)
                        val pcm = if (float) {
                            val fb = buf.slice().order(ByteOrder.nativeOrder()).asFloatBuffer()
                            ShortArray(fb.remaining()) { (fb.get().coerceIn(-1f, 1f) * 32767f).toInt().toShort() }
                        } else {
                            val sb = buf.slice().order(ByteOrder.nativeOrder()).asShortBuffer()
                            ShortArray(sb.remaining()).also { sb.get(it) }
                        }
                        keepGoing = onPcm(pcm, info.presentationTimeUs, rate, channels.coerceAtLeast(1))
                    }
                    codec.releaseOutputBuffer(o, false)
                    if (!keepGoing || info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) break
                } else if (o == MediaCodec.INFO_TRY_AGAIN_LATER && inputDone && ++idle > 500) {
                    break
                }
            }
        } catch (e: Exception) {
            android.util.Log.e("mpaint", "sound did not decode", e)
        } finally {
            try {
                codec.stop()
            } catch (_: Exception) {
            }
            codec.release()
            ex.release()
        }
        return duration
    }

    /** Length in milliseconds and [buckets] loudness peaks from 0 to 1. */
    fun info(path: String, buckets: Int): Map<String, Any>? {
        val (ex, format) = open(path) ?: return null
        ex.release()
        val durationUs = if (format.containsKey(MediaFormat.KEY_DURATION)) format.getLong(MediaFormat.KEY_DURATION) else 0L
        if (durationUs <= 0) return null
        val n = buckets.coerceIn(1, 4000)
        val peaks = DoubleArray(n)
        decode(path) { pcm, timeUs, rate, channels ->
            val frames = pcm.size / channels
            for (k in 0 until frames) {
                val t = timeUs + k * 1_000_000L / rate
                val b = (t * n / durationUs).toInt().coerceIn(0, n - 1)
                for (c in 0 until channels) {
                    val v = kotlin.math.abs(pcm[k * channels + c].toInt()) / 32768.0
                    if (v > peaks[b]) peaks[b] = v
                }
            }
            true
        }
        return mapOf("durationMs" to (durationUs / 1000).toInt(), "peaks" to peaks.toList())
    }

    /** Encoded AAC samples for a muxer: their format and each sample's bytes and timing. */
    class Aac(val format: MediaFormat, val samples: List<Pair<ByteArray, MediaCodec.BufferInfo>>)

    /**
     * The sound from [startUs] for at most [lengthUs], as AAC timed from 0.
     * AAC sounds (M4A) are copied as they are; others are decoded and
     * encoded again with the phone's own AAC encoder.
     */
    fun aac(path: String, startUs: Long, lengthUs: Long): Aac? {
        val (ex, format) = open(path) ?: return null
        val mime = format.getString(MediaFormat.KEY_MIME)
        if (mime == MediaFormat.MIMETYPE_AUDIO_AAC) {
            try {
                val max = if (format.containsKey(MediaFormat.KEY_MAX_INPUT_SIZE)) format.getInteger(MediaFormat.KEY_MAX_INPUT_SIZE) else 256 * 1024
                val buf = ByteBuffer.allocate(max.coerceAtLeast(64 * 1024))
                ex.seekTo(startUs, MediaExtractor.SEEK_TO_PREVIOUS_SYNC)
                val out = ArrayList<Pair<ByteArray, MediaCodec.BufferInfo>>()
                while (true) {
                    buf.clear()
                    val size = ex.readSampleData(buf, 0)
                    if (size < 0) break
                    val t = ex.sampleTime - startUs
                    if (t > lengthUs) break
                    if (t >= 0) {
                        val bytes = ByteArray(size)
                        buf.get(bytes, 0, size)
                        val info = MediaCodec.BufferInfo()
                        info.set(0, size, t, MediaCodec.BUFFER_FLAG_KEY_FRAME)
                        out.add(bytes to info)
                    }
                    ex.advance()
                }
                return if (out.isEmpty()) null else Aac(format, out)
            } catch (e: Exception) {
                android.util.Log.e("mpaint", "sound did not copy", e)
                return null
            } finally {
                ex.release()
            }
        }
        ex.release()
        return transcode(path, startUs, lengthUs)
    }

    private fun transcode(path: String, startUs: Long, lengthUs: Long): Aac? {
        var encoder: MediaCodec? = null
        var outFormat: MediaFormat? = null
        val out = ArrayList<Pair<ByteArray, MediaCodec.BufferInfo>>()
        val info = MediaCodec.BufferInfo()
        var written = 0L
        var rate = 44100
        var channels = 2

        fun drain(end: Boolean) {
            val enc = encoder ?: return
            var idle = 0
            while (true) {
                val o = enc.dequeueOutputBuffer(info, if (end) TIMEOUT_US else 0)
                if (o == MediaCodec.INFO_TRY_AGAIN_LATER) {
                    if (!end || ++idle > 500) return
                } else if (o == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    outFormat = enc.outputFormat
                } else if (o >= 0) {
                    val buf = enc.getOutputBuffer(o)
                    if (buf != null && info.size > 0 && info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG == 0) {
                        buf.position(info.offset)
                        val bytes = ByteArray(info.size)
                        buf.get(bytes)
                        val copy = MediaCodec.BufferInfo()
                        copy.set(0, info.size, info.presentationTimeUs, info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM.inv())
                        out.add(bytes to copy)
                    }
                    enc.releaseOutputBuffer(o, false)
                    if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) return
                }
            }
        }

        fun feed(pcm: ShortArray, from: Int, count: Int) {
            val enc = encoder ?: return
            var at = from
            val end = from + count
            while (at < end) {
                val i = enc.dequeueInputBuffer(TIMEOUT_US)
                if (i < 0) {
                    drain(false)
                    continue
                }
                val buf = enc.getInputBuffer(i) ?: return
                buf.clear()
                buf.order(ByteOrder.nativeOrder())
                val n = minOf(end - at, buf.remaining() / 2)
                buf.asShortBuffer().put(pcm, at, n)
                val timeUs = written * 1_000_000L / (rate.toLong() * channels)
                enc.queueInputBuffer(i, 0, n * 2, timeUs, 0)
                written += n
                at += n
                drain(false)
            }
        }

        try {
            decode(path) { pcm, timeUs, r, ch ->
                if (encoder == null) {
                    rate = r
                    channels = ch.coerceIn(1, 2)
                    val f = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, rate, channels)
                    f.setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC)
                    f.setInteger(MediaFormat.KEY_BIT_RATE, 128_000)
                    f.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 64 * 1024)
                    val enc = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC)
                    enc.configure(f, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                    enc.start()
                    encoder = enc
                }
                // Keep only [startUs, startUs + lengthUs), mono or stereo.
                val frames = pcm.size / ch
                val first = (((startUs - timeUs).coerceAtLeast(0) * r) / 1_000_000L).toInt().coerceIn(0, frames)
                val last = (((startUs + lengthUs - timeUs) * r) / 1_000_000L).toInt().coerceIn(0, frames)
                if (last > first) {
                    val use = if (ch == channels) {
                        pcm.copyOfRange(first * ch, last * ch)
                    } else {
                        ShortArray((last - first) * channels) { k -> pcm[(first + k / channels) * ch + (k % channels)] }
                    }
                    feed(use, 0, use.size)
                }
                timeUs < startUs + lengthUs
            }
            val enc = encoder ?: return null
            val i = enc.dequeueInputBuffer(TIMEOUT_US * 50)
            if (i >= 0) {
                val timeUs = written * 1_000_000L / (rate.toLong() * channels)
                enc.queueInputBuffer(i, 0, 0, timeUs, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
            }
            drain(true)
        } catch (e: Exception) {
            android.util.Log.e("mpaint", "sound did not encode", e)
            return null
        } finally {
            encoder?.let {
                try {
                    it.stop()
                } catch (_: Exception) {
                }
                it.release()
            }
        }
        val f = outFormat ?: return null
        return if (out.isEmpty()) null else Aac(f, out)
    }
}
