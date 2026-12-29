package dev.mpaint.mpaint

import android.view.Surface
import io.flutter.embedding.engine.plugins.FlutterPlugin
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import io.flutter.view.TextureRegistry

/**
 * Gives the MPaint engine a Surface from Flutter's SurfaceProducer. The engine
 * draws into it with Vulkan or OpenGL ES, and Flutter shows it as a Texture
 * widget, with no copy per frame.
 */
class MpaintPlugin : FlutterPlugin, MethodChannel.MethodCallHandler {
    private lateinit var channel: MethodChannel
    private var textures: TextureRegistry? = null
    private val views = HashMap<Long, View>()

    private inner class View(val canvas: Long, val producer: TextureRegistry.SurfaceProducer) :
        TextureRegistry.SurfaceProducer.Callback {
        var width = 1
        var height = 1

        fun attach() {
            val surface: Surface = producer.surface
            if (!nativeAttachSurface(canvas, surface, width, height)) {
                android.util.Log.e("mpaint", "could not attach the surface")
            }
        }

        override fun onSurfaceAvailable() = attach()

        override fun onSurfaceCleanup() = nativeDetachSurface(canvas)
    }

    override fun onAttachedToEngine(binding: FlutterPlugin.FlutterPluginBinding) {
        textures = binding.textureRegistry
        channel = MethodChannel(binding.binaryMessenger, "dev.mpaint/mpaint")
        channel.setMethodCallHandler(this)
    }

    override fun onDetachedFromEngine(binding: FlutterPlugin.FlutterPluginBinding) {
        channel.setMethodCallHandler(null)
        Sound.stop()
        for (v in views.values) {
            nativeDetachSurface(v.canvas)
            v.producer.release()
        }
        views.clear()
        textures = null
    }

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "playSound" -> {
                val path = call.argument<String>("path") ?: return result.error("bad_args", "no path", null)
                result.success(Sound.play(path, (call.argument<Number>("startMs") ?: 0).toInt()))
                return
            }
            "stopSound" -> {
                Sound.stop()
                result.success(true)
                return
            }
            "soundInfo" -> {
                val path = call.argument<String>("path") ?: return result.error("bad_args", "no path", null)
                val buckets = (call.argument<Number>("buckets") ?: 400).toInt()
                val main = android.os.Handler(android.os.Looper.getMainLooper())
                Thread {
                    val info = Sound.info(path, buckets)
                    main.post { result.success(info) }
                }.apply { name = "mpaint-sound-info" }.start()
                return
            }
        }
        if (call.method == "encodeTimelapse") {
            val frames = call.argument<List<String>>("frames") ?: emptyList()
            val output = call.argument<String>("output") ?: return result.error("bad_args", "no output", null)
            val fps = (call.argument<Number>("fps") ?: 30).toInt()
            val hold = (call.argument<Number>("holdLast") ?: 0).toInt()
            val audio = call.argument<String>("audio")
            val audioStart = (call.argument<Number>("audioStartMs") ?: 0).toLong()
            val main = android.os.Handler(android.os.Looper.getMainLooper())
            // Encoding takes a while; keep it off the UI thread.
            Thread {
                val ok = TimelapseVideo.encode(frames, output, fps, hold, audio, audioStart)
                main.post { result.success(ok) }
            }.apply { name = "mpaint-timelapse-video" }.start()
            return
        }
        val canvas = (call.argument<Number>("canvas") ?: 0).toLong()
        if (canvas == 0L) {
            result.error("bad_args", "no canvas", null)
            return
        }
        when (call.method) {
            "createView" -> {
                val registry = textures ?: return result.error("detached", "plugin is detached", null)
                views.remove(canvas)?.let {
                    nativeDetachSurface(canvas)
                    it.producer.release()
                }
                val producer = registry.createSurfaceProducer()
                val view = View(canvas, producer)
                view.width = (call.argument<Number>("width") ?: 1).toInt().coerceAtLeast(1)
                view.height = (call.argument<Number>("height") ?: 1).toInt().coerceAtLeast(1)
                producer.setSize(view.width, view.height)
                producer.setCallback(view)
                views[canvas] = view
                view.attach()
                result.success(producer.id())
            }
            "resizeView" -> {
                val view = views[canvas] ?: return result.error("no_view", "no view for canvas", null)
                view.width = (call.argument<Number>("width") ?: 1).toInt().coerceAtLeast(1)
                view.height = (call.argument<Number>("height") ?: 1).toInt().coerceAtLeast(1)
                nativeDetachSurface(canvas)
                view.producer.setSize(view.width, view.height)
                view.attach()
                result.success(null)
            }
            "disposeView" -> {
                views.remove(canvas)?.let {
                    nativeDetachSurface(canvas)
                    it.producer.release()
                }
                result.success(null)
            }
            else -> result.notImplemented()
        }
    }

    companion object {
        init {
            System.loadLibrary("mpaint_ffi")
        }

        @JvmStatic external fun nativeAttachSurface(canvas: Long, surface: Surface, width: Int, height: Int): Boolean

        @JvmStatic external fun nativeDetachSurface(canvas: Long)
    }
}
