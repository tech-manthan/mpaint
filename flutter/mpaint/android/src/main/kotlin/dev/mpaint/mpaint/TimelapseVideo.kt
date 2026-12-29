package dev.mpaint.mpaint

import android.graphics.BitmapFactory
import android.graphics.Color
import android.graphics.Rect
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.MediaMuxer
import java.io.File

/**
 * Turns timelapse frames (JPEG files, oldest first) into an H.264 MP4 with
 * the phone's own video encoder, so no codec ships with the app. Frames are
 * drawn onto the encoder's input surface and timed evenly at [fps].
 */
internal object TimelapseVideo {
    private const val TIMEOUT_US = 10_000L

    fun encode(
        frames: List<String>,
        output: String,
        fps: Int,
        holdLast: Int,
        audio: String? = null,
        audioStartMs: Long = 0,
    ): Boolean {
        if (frames.isEmpty()) return false
        val rate = fps.coerceIn(1, 60)
        val hold = holdLast.coerceIn(0, 600)
        // The sound under the video, cut to the video's length.
        val sound = audio?.let {
            Sound.aac(it, audioStartMs.coerceAtLeast(0) * 1000, (frames.size + hold) * 1_000_000L / rate)
        }
        val first = BitmapFactory.decodeFile(frames[0]) ?: return false
        // Encoders want even sizes.
        val width = first.width and 1.inv()
        val height = first.height and 1.inv()
        first.recycle()
        if (width < 16 || height < 16) return false
        val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
            setInteger(MediaFormat.KEY_BIT_RATE, (width.toLong() * height * rate / 5).coerceIn(1_000_000L, 20_000_000L).toInt())
            setInteger(MediaFormat.KEY_FRAME_RATE, rate)
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1)
            // Frames are timed in the order they come out, so no B-frames.
            setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
        }
        val out = File(output)
        out.delete()
        val codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
        var muxer: MediaMuxer? = null
        var started = false
        var ok = false
        try {
            codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            val surface = codec.createInputSurface()
            codec.start()
            val mux = MediaMuxer(output, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
            muxer = mux
            val info = MediaCodec.BufferInfo()
            var track = -1
            var written = 0L
            val frameUs = 1_000_000L / rate

            // Moves finished frames to the file. At the end, waits for the
            // encoder to say it is done (or gives up after about 5 s).
            fun drain(end: Boolean) {
                var idle = 0
                while (true) {
                    val i = codec.dequeueOutputBuffer(info, if (end) TIMEOUT_US else 0)
                    if (i == MediaCodec.INFO_TRY_AGAIN_LATER) {
                        if (!end || ++idle > 500) return
                    } else if (i == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                        track = mux.addTrack(codec.outputFormat)
                        val soundTrack = sound?.let { mux.addTrack(it.format) }
                        mux.start()
                        started = true
                        if (sound != null && soundTrack != null) {
                            for ((bytes, info0) in sound.samples) {
                                mux.writeSampleData(soundTrack, java.nio.ByteBuffer.wrap(bytes), info0)
                            }
                        }
                    } else if (i >= 0) {
                        val buf = codec.getOutputBuffer(i)
                        if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) info.size = 0
                        if (info.size > 0 && buf != null && track >= 0) {
                            info.presentationTimeUs = written * frameUs
                            written++
                            mux.writeSampleData(track, buf, info)
                        }
                        codec.releaseOutputBuffer(i, false)
                        if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) return
                    }
                }
            }

            val dst = Rect(0, 0, width, height)
            val list = frames + List(hold) { frames.last() }
            var last: android.graphics.Bitmap? = null
            var lastPath: String? = null
            for (path in list) {
                if (path != lastPath) {
                    last?.recycle()
                    last = BitmapFactory.decodeFile(path)
                    lastPath = path
                }
                val bmp = last ?: continue
                val canvas = surface.lockHardwareCanvas()
                canvas.drawColor(Color.WHITE)
                canvas.drawBitmap(bmp, null, dst, null)
                surface.unlockCanvasAndPost(canvas)
                drain(false)
            }
            last?.recycle()
            codec.signalEndOfInputStream()
            drain(true)
            surface.release()
            ok = started && written > 0
        } catch (e: Exception) {
            android.util.Log.e("mpaint", "timelapse video failed", e)
        } finally {
            try {
                codec.stop()
            } catch (_: Exception) {
            }
            codec.release()
            try {
                if (started) muxer?.stop()
            } catch (e: Exception) {
                ok = false
            }
            muxer?.release()
        }
        if (!ok) out.delete()
        return ok
    }
}
