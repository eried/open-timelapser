package org.opentimelapser.opentimelapser

import android.view.Surface
import io.flutter.embedding.engine.renderer.FlutterRenderer
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import io.flutter.view.TextureRegistry

/** The photo engine. */
object Native {
    init {
        System.loadLibrary("otl")
    }

    /** What the preview is drawn on, or null when it goes away. Returns once the old one is free. */
    @JvmStatic
    external fun surface(surface: Surface?)
}

/** The preview: a picture in Flutter that the engine draws into by itself. */
class Screen(renderer: FlutterRenderer) : MethodChannel.MethodCallHandler, TextureRegistry.SurfaceProducer.Callback {
    private val picture = renderer.createSurfaceProducer().also { it.setCallback(this) }

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "texture" -> result.success(picture.id())
            "size" -> {
                val (w, h) = call.arguments as List<Int>
                if (w != picture.width || h != picture.height) {
                    Native.surface(null)
                    picture.setSize(w, h)
                }
                Native.surface(picture.surface)
                result.success(null)
            }
            else -> result.notImplemented()
        }
    }

    override fun onSurfaceAvailable() = Native.surface(picture.surface)

    override fun onSurfaceCleanup() = Native.surface(null)
}
