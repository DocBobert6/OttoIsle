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
        // Guarded end to end: the controller construction and the show
        // call must never kill the service. Anything that escapes here
        // (an Error from the window system, a native load failure the
        // controller did not already record) is logged and recorded, and
        // the service stays alive with no island rather than dying.
        try {
            // A reconnect can deliver onServiceConnected again without an
            // intervening onDestroy: hide any previous controller first,
            // or its window and its geometry/preview listeners would leak
            // alongside the new controller's (v0.3.1 hardening). hide()
            // is a no-op when the old overlay never showed.
            overlay?.hide()
            overlay = IsleOverlayController(this)
            overlay?.show()
        } catch (e: Throwable) {
            Log.w(TAG, "Island could not start; service stays alive without it", e)
            if (IsleStateHolder.lastFailure == null) {
                IsleStateHolder.recordFailure("Island could not start", e)
            }
        }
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
