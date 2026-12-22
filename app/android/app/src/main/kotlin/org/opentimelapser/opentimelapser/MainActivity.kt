package org.opentimelapser.opentimelapser

import android.content.Context
import android.content.Intent
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.WindowManager
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    private var links: MethodChannel? = null
    private var pads: MethodChannel? = null
    private lateinit var files: Files

    /**
     * The app's own code outlives this window. The photo engine reports back to it from its own
     * threads, also while an export goes on in the background. It is started by the window itself,
     * once everything below is ready to answer it.
     */
    override fun provideFlutterEngine(context: Context): FlutterEngine = kept ?: FlutterEngine(context.applicationContext).also { kept = it }

    override fun configureFlutterEngine(engine: FlutterEngine) {
        super.configureFlutterEngine(engine)
        val m = engine.dartExecutor.binaryMessenger
        links = MethodChannel(m, "opentimelapser/link").apply {
            setMethodCallHandler { call, result ->
                if (call.method == "first") {
                    result.success(intent?.dataString)
                    // Once is enough: turning the phone must not connect again.
                    intent?.data = null
                } else {
                    result.notImplemented()
                }
            }
        }
        EventChannel(m, "opentimelapser/hold").setStreamHandler(Hold())
        pads = MethodChannel(m, "opentimelapser/pad")
        screen = screen ?: Screen(engine.renderer)
        MethodChannel(m, "opentimelapser/preview").setMethodCallHandler(screen)
        files = Files(this, MethodChannel(m, "opentimelapser/files"))
    }

    /** Back on the first screen leaves the app as it is, instead of ending it. */
    override fun popSystemNavigator(): Boolean {
        moveTaskToBack(true)
        return true
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        intent.dataString?.let { links?.invokeMethod("link", it) }
    }

    override fun onResume() {
        super.onResume()
        files.look()
    }

    override fun onDestroy() {
        files.close()
        super.onDestroy()
    }

    @Deprecated("The plain way is enough here")
    override fun onActivityResult(request: Int, result: Int, data: Intent?) {
        if (!files.picked(request, result, data)) super.onActivityResult(request, result, data)
    }

    // ---- Game controllers ----

    private val axes = FloatArray(6)
    private var held = 0

    private fun tell(name: String?) {
        pads?.invokeMethod("pad", if (name == null) null else listOf(name, axes.map { it.toDouble() }, held))
    }

    override fun dispatchGenericMotionEvent(e: MotionEvent): Boolean {
        if (e.source and InputDevice.SOURCE_JOYSTICK != InputDevice.SOURCE_JOYSTICK || e.action != MotionEvent.ACTION_MOVE) return super.dispatchGenericMotionEvent(e)
        val a = { k: Int -> e.getAxisValue(k) }
        axes[0] = a(MotionEvent.AXIS_X)
        axes[1] = -a(MotionEvent.AXIS_Y)
        axes[2] = a(MotionEvent.AXIS_Z)
        axes[3] = -a(MotionEvent.AXIS_RZ)
        // Makers disagree on which axes the triggers are.
        axes[4] = maxOf(a(MotionEvent.AXIS_RTRIGGER), a(MotionEvent.AXIS_GAS))
        axes[5] = maxOf(a(MotionEvent.AXIS_LTRIGGER), a(MotionEvent.AXIS_BRAKE))
        val hat = a(MotionEvent.AXIS_HAT_X)
        held = held and (LEFT or RIGHT).inv() or (if (hat < -0.5f) LEFT else 0) or (if (hat > 0.5f) RIGHT else 0)
        tell(e.device?.name ?: "Controller")
        return true
    }

    override fun dispatchKeyEvent(e: KeyEvent): Boolean {
        val bit = if (e.source and InputDevice.SOURCE_GAMEPAD == InputDevice.SOURCE_GAMEPAD || e.source and InputDevice.SOURCE_JOYSTICK == InputDevice.SOURCE_JOYSTICK) BUTTONS[e.keyCode] else null
        if (bit == null) return super.dispatchKeyEvent(e)
        held = if (e.action == KeyEvent.ACTION_DOWN) held or bit else held and bit.inv()
        tell(e.device?.name ?: "Controller")
        return true
    }

    override fun onWindowFocusChanged(focus: Boolean) {
        super.onWindowFocusChanged(focus)
        // Buttons let go elsewhere are never heard, so nothing counts as held.
        if (!focus && (held != 0 || axes.any { it != 0f })) {
            held = 0
            axes.fill(0f)
            tell("Controller")
        }
    }

    /** How the phone is held. The screen stays on while somebody listens. */
    private inner class Hold : EventChannel.StreamHandler, SensorEventListener {
        private val sensors get() = getSystemService(SENSOR_SERVICE) as SensorManager
        private var sink: EventChannel.EventSink? = null
        private val q = FloatArray(4)

        override fun onListen(args: Any?, events: EventChannel.EventSink) {
            // The game kind leaves the compass out, so metal nearby can't turn the view.
            val s = sensors.getDefaultSensor(Sensor.TYPE_GAME_ROTATION_VECTOR) ?: sensors.getDefaultSensor(Sensor.TYPE_ROTATION_VECTOR)
            if (s == null) {
                events.error("none", "This phone can't tell how it is held.", null)
                return
            }
            sink = events
            sensors.registerListener(this, s, SensorManager.SENSOR_DELAY_GAME)
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }

        override fun onCancel(args: Any?) {
            sink = null
            sensors.unregisterListener(this)
            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }

        override fun onSensorChanged(e: SensorEvent) {
            SensorManager.getQuaternionFromVector(q, e.values)
            sink?.success(doubleArrayOf(q[1].toDouble(), q[2].toDouble(), q[3].toDouble(), q[0].toDouble()))
        }

        override fun onAccuracyChanged(s: Sensor?, accuracy: Int) {}
    }

    private companion object {
        var kept: FlutterEngine? = null
        var screen: Screen? = null

        const val LEFT = 128
        const val RIGHT = 256

        /** In the order the engine's `otl_pad` takes them. */
        val BUTTONS = mapOf(
            KeyEvent.KEYCODE_BUTTON_A to 1,
            KeyEvent.KEYCODE_BUTTON_B to 2,
            KeyEvent.KEYCODE_BUTTON_X to 4,
            KeyEvent.KEYCODE_BUTTON_Y to 8,
            KeyEvent.KEYCODE_BUTTON_L1 to 16,
            KeyEvent.KEYCODE_BUTTON_R1 to 32,
            KeyEvent.KEYCODE_BUTTON_START to 64,
            KeyEvent.KEYCODE_DPAD_LEFT to LEFT,
            KeyEvent.KEYCODE_DPAD_RIGHT to RIGHT,
        )
    }
}
