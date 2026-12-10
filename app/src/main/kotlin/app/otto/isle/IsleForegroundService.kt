package app.otto.isle

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.IBinder
import android.util.Log

/**
 * Keeps the island alive while it is on screen (PLAN §6).
 *
 * Foreground service, type `specialUse` (declared in the manifest). The
 * Android 15 rule is honoured by the caller: [IsleOverlayController] shows
 * the overlay window FIRST and only then calls [start] — never the reverse.
 * A start refused by the system is logged, never crash-looped; the next
 * user-visible launch retries it.
 */
class IsleForegroundService : Service() {

    companion object {
        private const val TAG = "IsleForegroundService"
        private const val CHANNEL_ID = "isle-keep-alive"
        private const val NOTIFICATION_ID = 1

        /** True between [onCreate] and [onDestroy]; a best-effort signal. */
        @Volatile
        var isRunning = false
            private set

        fun start(context: Context) {
            try {
                context.startForegroundService(Intent(context, IsleForegroundService::class.java))
            } catch (e: Exception) {
                // ForegroundServiceStartNotAllowedException (or a SecurityException
                // on older releases): the system refused the start. Log it and
                // retry on the next user-visible launch — never crash-loop.
                Log.w(TAG, "Foreground service start refused; retrying on next launch", e)
            }
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, IsleForegroundService::class.java))
        }
    }

    override fun onCreate() {
        super.onCreate()
        isRunning = true
        val manager = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        manager.createNotificationChannel(
            NotificationChannel(
                CHANNEL_ID,
                "Otto Isle",
                NotificationManager.IMPORTANCE_LOW,
            ).apply {
                description = "Keeps the island visible while it is on screen."
                setShowBadge(false)
            },
        )
        val notification = Notification.Builder(this, CHANNEL_ID)
            .setContentTitle("Otto Isle is running")
            .setContentText("The island is active.")
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setOngoing(true)
            .build()
        startForeground(NOTIFICATION_ID, notification)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // If the system kills the service, bring it back: the island is
        // meant to be persistent while its permissions are granted.
        return START_STICKY
    }

    override fun onDestroy() {
        isRunning = false
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null
}
