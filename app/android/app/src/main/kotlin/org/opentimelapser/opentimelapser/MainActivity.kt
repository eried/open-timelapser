package org.opentimelapser.opentimelapser

import android.content.Intent
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.view.WindowManager
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    private var links: MethodChannel? = null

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
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        intent.dataString?.let { links?.invokeMethod("link", it) }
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
}
