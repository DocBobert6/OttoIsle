package app.otto.isle

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log

/**
 * BOOT_COMPLETED receiver (PLAN §6).
 *
 * The island's boot path is deliberately passive: an enabled accessibility
 * service is restarted by the system on its own after boot, and the service
 * then shows the overlay and starts the foreground service. Starting a
 * foreground service directly from boot — without a visible overlay window
 * — is refused on Android 15, so this receiver never attempts it and never
 * re-launches in a loop. If the service is not enabled, the next
 * user-visible launch of the app explains the missing grant in plain
 * language instead.
 */
class IsleBootReceiver : BroadcastReceiver() {

    companion object {
        private const val TAG = "IsleBootReceiver"
    }

    override fun onReceive(context: Context, intent: Intent?) {
        if (intent?.action != Intent.ACTION_BOOT_COMPLETED) return
        Log.i(
            TAG,
            "Boot completed; the island restarts via the accessibility " +
                "service when it is enabled",
        )
    }
}
