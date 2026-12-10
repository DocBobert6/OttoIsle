package app.otto.isle

import android.accessibilityservice.AccessibilityService
import android.util.Log
import android.view.accessibility.AccessibilityEvent

/**
 * Hosts the island overlay (PLAN §6, §7 Build 1).
 *
 * The accessibility overlay (`TYPE_ACCESSIBILITY_OVERLAY`) is the only way
 * a normal app can draw over the status bar and lock screen, which is why
 * the overlay lives here. `canRetrieveWindowContent=false` (declared in
 * the service config): the service never reads window content — in this
 * build it does not even look at events, it only shows the idle pill and
 * hides it again when interrupted or destroyed.
 */
class IsleAccessibilityService : AccessibilityService() {

    companion object {
        private const val TAG = "IsleAccessibilityService"
    }

    private var overlay: IsleOverlayController? = null

    override fun onServiceConnected() {
        super.onServiceConnected()
        Log.i(TAG, "Accessibility service connected; showing the island")
        overlay = IsleOverlayController(this)
        overlay?.show()
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        // Build 1: no window-content reading, no gesture handling. The
        // service exists to host the overlay; events are ignored.
    }

    override fun onInterrupt() {
        overlay?.hide()
    }

    override fun onDestroy() {
        overlay?.hide()
        overlay = null
        super.onDestroy()
    }
}
