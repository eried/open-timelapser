package org.opentimelapser.opentimelapser

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.os.PowerManager

/** Keeps the phone working on an export or an import with the screen off, and says how far it is. */
class Working : Service() {
    private var awake: PowerManager.WakeLock? = null

    override fun onBind(i: Intent?): IBinder? = null

    override fun onStartCommand(i: Intent?, flags: Int, id: Int): Int {
        val n = note(this)
        startForeground(NOTE, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        up = true
        if (!wanted) {
            stopSelf()
        } else if (awake == null) {
            awake = (getSystemService(POWER_SERVICE) as PowerManager).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "opentimelapser:working").apply { acquire(6 * 60 * 60 * 1000L) }
        }
        // Without the app there is nothing to go on with.
        return START_NOT_STICKY
    }

    /** The system's time for work like this is up. The work itself goes on while the app is open. */
    override fun onTimeout(id: Int, type: Int) = stopSelf()

    override fun onDestroy() {
        awake?.let { if (it.isHeld) it.release() }
        awake = null
        running = false
        up = false
        super.onDestroy()
    }

    companion object {
        private const val NOTE = 1
        private const val OVER = 2
        private const val CHANNEL = "working"
        private var text = ""
        private var part: Double? = null
        private var running = false
        private var wanted = false

        /** Its notification is shown. Android ends an app that takes such a service back before that. */
        private var up = false

        fun show(c: Context, what: String, how: Double?) {
            text = what
            part = how
            wanted = true
            if (running) {
                manager(c).notify(NOTE, note(c))
                return
            }
            // Refused when the app is already out of sight; the work then goes on as long as the system lets it.
            running = runCatching { c.startForegroundService(Intent(c, Working::class.java)) }.isSuccess
        }

        fun end(c: Context) {
            wanted = false
            // One that is only just starting sees that it is not wanted, and ends by itself.
            if (up) c.stopService(Intent(c, Working::class.java))
            running = false
        }

        /** Says how the work ended, for as long as nobody has read it. */
        fun over(c: Context, what: String) = manager(c).notify(OVER, plain(c, what).setStyle(Notification.BigTextStyle().bigText(what)).setAutoCancel(true).build())

        private fun manager(c: Context) = c.getSystemService(NOTIFICATION_SERVICE) as NotificationManager

        /** A line that opens the app when it is pressed. */
        private fun plain(c: Context, title: String): Notification.Builder {
            manager(c).createNotificationChannel(NotificationChannel(CHANNEL, "Exports and imports", NotificationManager.IMPORTANCE_LOW))
            val open = PendingIntent.getActivity(c, 0, Intent(c, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP), PendingIntent.FLAG_IMMUTABLE)
            return Notification.Builder(c, CHANNEL).setSmallIcon(R.drawable.ic_note).setContentTitle(title).setContentIntent(open)
        }

        private fun note(c: Context): Notification {
            return plain(c, text)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setProgress(1000, ((part ?: 0.0) * 1000).toInt(), part == null)
                .build()
        }
    }
}
