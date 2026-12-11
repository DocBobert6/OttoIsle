package app.otto.isle

import android.content.Context
import android.graphics.PixelFormat
import android.graphics.Rect
import android.util.Log
import android.view.Gravity
import android.view.View
import android.view.WindowInsets
import android.view.WindowManager
import app.otto.isle.core.IsleSnapshot
import app.otto.isle.core.isleSnapshotForCutout

/**
 * The last snapshot the overlay rendered, and whether the overlay window is
 * currently on screen. In-memory only, read by the debug diagnostics screen
 * in [MainActivity]. No persistence: the snapshot is recomputed from the
 * live cutout every time the overlay is shown.
 */
object IsleStateHolder {
    @Volatile
    var lastSnapshot: IsleSnapshot? = null

    @Volatile
    var overlayVisible = false

    /**
     * One-line plain-language description of the most recent island
     * failure, or null when the island last started successfully.
     * Read by the release-visible onboarding screen in [MainActivity]. Set when
     * the native call fails or the overlay window cannot be added;
     * cleared on a successful [IsleOverlayController.show].
     */
    @Volatile
    var lastFailure: String? = null

    /** Record a failure as a single line: the prefix plus the exception's message. */
    fun recordFailure(prefix: String, e: Throwable) {
        val detail = (e.message ?: e.javaClass.simpleName)
            .replace('\n', ' ')
            .replace('\r', ' ')
        lastFailure = "$prefix ($detail)"
    }
}

/**
 * Owns the overlay window and the idle pill (PLAN §7, Build 1).
 *
 * Reads the DisplayCutout rect, sanity-checks it against the status-bar
 * height, asks the Rust core for the snapshot ([isleSnapshotForCutout]),
 * and renders the idle pill as a plain [View] with the rounded-rectangle
 * [R.drawable.isle_pill] background: pure black `#000000`, rounded pill,
 * exactly the snapshot rect — no text, no border, no glow. A plain View
 * on purpose: the pill needs no composition, and a ComposeView on a
 * service context is a crash suspect (v0.1.0 device gate).
 *
 * The window itself is exactly pill-sized, so touch is pill-only by
 * construction: everything else passes through, and a swipe down from the
 * top for the notification shade is never blocked.
 *
 * Failure policy (v0.1.1): the island degrades, it never kills the
 * service. A native load/call failure or an overlay-add failure is
 * logged, recorded in [IsleStateHolder.lastFailure], and [show] returns
 * without adding the window — the foreground service is only started
 * after a successful addView, so a failed show starts nothing.
 *
 * Kotlin owns no decision logic here: no priority, no classification, no
 * timer math, no animation physics — only the snapshot call and drawing.
 * No live activity, no notification preview, no transient alert, no
 * expanded view in this build.
 */
class IsleOverlayController(private val context: Context) {

    companion object {
        private const val TAG = "IsleOverlayController"
    }

    private val windowManager =
        context.getSystemService(Context.WINDOW_SERVICE) as WindowManager
    private var pillView: View? = null

    /** Show the overlay window, then start the foreground service (Android 15 rule). */
    fun show() {
        if (pillView != null) return
        val snapshot = snapshotForCutout() ?: run {
            Log.w(TAG, "No cutout and no fallback geometry; overlay not shown")
            return
        }
        if (!snapshot.visible) {
            Log.i(TAG, "Core snapshot says hidden; overlay not shown")
            return
        }
        val width = snapshot.pillRightPx - snapshot.pillLeftPx
        val height = snapshot.pillBottomPx - snapshot.pillTopPx
        if (width <= 0 || height <= 0) {
            Log.w(TAG, "Snapshot pill has no size ($width x $height); overlay not shown")
            return
        }
        val params = WindowManager.LayoutParams(
            width,
            height,
            WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT,
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            x = snapshot.pillLeftPx
            y = snapshot.pillTopPx
        }
        val view = View(context).apply {
            setBackgroundResource(R.drawable.isle_pill)
        }
        try {
            windowManager.addView(view, params)
        } catch (e: Throwable) {
            Log.w(TAG, "Could not add overlay window", e)
            IsleStateHolder.recordFailure(
                "Island could not start: overlay window could not be added", e,
            )
            return
        }
        pillView = view
        IsleStateHolder.lastSnapshot = snapshot
        IsleStateHolder.overlayVisible = true
        IsleStateHolder.lastFailure = null
        Log.i(TAG, "Overlay visible at [${snapshot.pillLeftPx},${snapshot.pillTopPx} - " +
            "${snapshot.pillRightPx},${snapshot.pillBottomPx}]")
        // Android 15 rule: the overlay window is visible NOW, so the
        // foreground service may start. Never the reverse order.
        IsleForegroundService.start(context)
    }

    /** Remove the overlay window and stop the foreground service. */
    fun hide() {
        val view = pillView ?: return
        pillView = null
        IsleStateHolder.overlayVisible = false
        try {
            windowManager.removeView(view)
        } catch (e: Exception) {
            Log.w(TAG, "Could not remove overlay window", e)
        }
        IsleForegroundService.stop(context)
    }

    /**
     * Reads the live cutout and status-bar geometry and asks the core for
     * the idle snapshot. Returns null only when no geometry at all could be
     * read (the caller then shows nothing rather than guessing).
     *
     * The native call is guarded: a library-load or call failure
     * (UnsatisfiedLinkError, Error, anything else) is logged and recorded
     * in [IsleStateHolder.lastFailure] instead of escaping — the service
     * must survive a native core that will not load on-device.
     */
    private fun snapshotForCutout(): IsleSnapshot? {
        val metrics = try {
            windowManager.currentWindowMetrics
        } catch (e: Exception) {
            Log.w(TAG, "Could not read window metrics", e)
            return null
        }
        val insets = metrics.windowInsets
        val statusBarHeight = insets.getInsets(WindowInsets.Type.statusBars()).top
        val density = context.resources.displayMetrics.density
        val screenWidth = metrics.bounds.width()
        val screenHeight = metrics.bounds.height()
        // The cutout is a centred punch-hole on the Pixel 10a (the easy
        // case). Take the first bounding rect; if the device reports none,
        // fall back to a small centred rect at the top so the island still
        // renders as an idle pill instead of vanishing.
        val cutoutRect: Rect = insets.displayCutout?.boundingRects?.firstOrNull()
            ?: run {
                val halfWidth = (30 * density).toInt()
                Rect(
                    screenWidth / 2 - halfWidth,
                    0,
                    screenWidth / 2 + halfWidth,
                    maxOf(statusBarHeight / 2, 1),
                )
            }
        // Sanity-check against the status-bar height (PLAN §6): some skins
        // pad the cutout rect. The core clamps the pill to the status bar;
        // a cutout taller than the whole screen is not a cutout at all.
        if (cutoutRect.height() > screenHeight || cutoutRect.width() > screenWidth) {
            Log.w(TAG, "Cutout rect $cutoutRect is implausible for a " +
                "${screenWidth}x$screenHeight screen; ignoring it")
            return null
        }
        return try {
            isleSnapshotForCutout(
                cutoutLeft = cutoutRect.left,
                cutoutTop = cutoutRect.top,
                cutoutRight = cutoutRect.right,
                cutoutBottom = cutoutRect.bottom,
                statusBarHeightPx = statusBarHeight,
                screenWidthPx = screenWidth,
                screenHeightPx = screenHeight,
                density = density,
            )
        } catch (e: Throwable) {
            Log.w(TAG, "Native core call failed; overlay not shown", e)
            IsleStateHolder.recordFailure(
                "Island could not start: native core unavailable", e,
            )
            null
        }
    }
}
