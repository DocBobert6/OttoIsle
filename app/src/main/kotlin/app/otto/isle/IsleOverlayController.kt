package app.otto.isle

import android.animation.Animator
import android.animation.AnimatorListenerAdapter
import android.animation.ValueAnimator
import android.content.Context
import android.content.SharedPreferences
import android.graphics.PixelFormat
import android.graphics.Rect
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.GestureDetector
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.widget.FrameLayout
import app.otto.isle.core.IsleIslandSet
import app.otto.isle.core.IsleKind
import app.otto.isle.core.IsleSnapshot
import app.otto.isle.core.IsleState
import app.otto.isle.core.IsleStateEvent
import app.otto.isle.core.IsleStateMachine
import app.otto.isle.core.isleExpandedHeightCapPx
import app.otto.isle.core.isleExpandedWidthPx
import app.otto.isle.core.isleMediaPositionNow
import app.otto.isle.core.isleMediaSeekClamped
import app.otto.isle.core.isleSnapshotForCutoutWithGeometry
import app.otto.isle.core.isleSpringCurve
import kotlin.math.roundToInt

/**
 * The last snapshot the overlay rendered, and whether the overlay window is
 * currently on screen. In-memory only, read by the debug diagnostics screen
 * in [MainActivity]. No persistence: the snapshot is recomputed from the
 * stored app-window cutout ([IsleCutoutStore]) every time the overlay is shown.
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

    /**
     * True only while the Otto Isle Settings screen is in the foreground
     * (v0.3.1): the overlay then draws a thin light outline around the
     * island so the pure-black pill is visible against the pure-black
     * Settings background while the size/position sliders are adjusted.
     * In-memory only, never persisted — process death must not leave the
     * outline on. Set by [MainActivity] (onResume when Settings is
     * showing, onPause otherwise); read by [IsleOverlayController] when
     * it shows and on every state morph.
     */
    @Volatile
    var settingsPreviewActive = false
        private set

    /**
     * Listeners notified when [settingsPreviewActive] changes. Held in a
     * copy-on-write set: registration happens on the main thread today,
     * but the flag is volatile and listeners may be notified from
     * whichever thread flips it, so iteration must be safe either way.
     * Listeners are responsible for posting their own work to the main
     * thread.
     */
    private val settingsPreviewListeners =
        java.util.concurrent.CopyOnWriteArraySet<() -> Unit>()

    fun addSettingsPreviewListener(listener: () -> Unit) {
        settingsPreviewListeners.add(listener)
    }

    fun removeSettingsPreviewListener(listener: () -> Unit) {
        settingsPreviewListeners.remove(listener)
    }

    /** Flip the Settings preview outline; notifies listeners on change only. */
    fun setSettingsPreviewActive(active: Boolean) {
        if (settingsPreviewActive == active) return
        settingsPreviewActive = active
        for (listener in settingsPreviewListeners) {
            listener()
        }
    }

    /** Record a failure as a single line: the prefix plus the exception's message. */
    fun recordFailure(prefix: String, e: Throwable) {
        val detail = (e.message ?: e.javaClass.simpleName)
            .replace('\n', ' ')
            .replace('\r', ' ')
        lastFailure = "$prefix ($detail)"
    }
}

/**
 * The cutout rect as measured from the app window, stored persistently
 * (v0.1.1 device gate — fix 2).
 *
 * The accessibility service cannot measure the cutout itself: its own
 * window metrics (`windowManager.currentWindowMetrics`) do NOT give the
 * true on-screen cutout position on the Pixel 10a — that rect drew the
 * idle pill well below the hole in v0.1.0. The cutout is a fixed property
 * of the device, so [MainActivity] reads it from its own window
 * (`window.decorView.rootWindowInsets`, the same source the diagnostics
 * screen uses) whenever the app runs and stores it here; the service
 * reads it back, including after a reboot. SharedPreferences, not a new
 * file: one small rect plus the status-bar height.
 *
 * Only a real measurement ever overwrites the stored rect. A missing or
 * empty rect is ignored, so a half-ready insets read can never clobber a
 * good stored value.
 */
object IsleCutoutStore {

    private const val PREFS_NAME = "isle_cutout"
    private const val KEY_PRESENT = "present"
    private const val KEY_LEFT = "cutout_left"
    private const val KEY_TOP = "cutout_top"
    private const val KEY_RIGHT = "cutout_right"
    private const val KEY_BOTTOM = "cutout_bottom"
    private const val KEY_STATUS_BAR_HEIGHT = "status_bar_height_px"

    /** The stored app-window cutout plus the status-bar height it was measured with. */
    data class StoredCutout(val rect: Rect, val statusBarHeightPx: Int)

    /** Persist a cutout measured from the app window. Ignores empty rects. */
    fun save(context: Context, cutout: Rect, statusBarHeightPx: Int) {
        if (cutout.isEmpty) return
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit()
            .putInt(KEY_LEFT, cutout.left)
            .putInt(KEY_TOP, cutout.top)
            .putInt(KEY_RIGHT, cutout.right)
            .putInt(KEY_BOTTOM, cutout.bottom)
            .putInt(KEY_STATUS_BAR_HEIGHT, statusBarHeightPx)
            .putBoolean(KEY_PRESENT, true)
            .apply()
    }

    /** The stored app-window cutout, or null when the app has never measured one. */
    fun load(context: Context): StoredCutout? {
        val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        if (!prefs.getBoolean(KEY_PRESENT, false)) return null
        val rect = Rect(
            prefs.getInt(KEY_LEFT, 0),
            prefs.getInt(KEY_TOP, 0),
            prefs.getInt(KEY_RIGHT, 0),
            prefs.getInt(KEY_BOTTOM, 0),
        )
        if (rect.isEmpty) return null
        return StoredCutout(rect, prefs.getInt(KEY_STATUS_BAR_HEIGHT, 0))
    }
}

/**
 * Owns the overlay window and the island (PLAN §7, Builds 1–3).
 *
 * Reads the cutout rect the app measured from its own window and stored
 * in [IsleCutoutStore] — never the service's own window metrics, which do
 * not give the true on-screen cutout position on the Pixel 10a (v0.1.1
 * device gate) — sanity-checks it against the screen, asks the Rust core
 * for the snapshot ([isleSnapshotForCutoutWithGeometry], with the stored
 * manual pill geometry from [IsleSettingsStore]), and renders the island as
 * plain Views in one window: the idle pill (a plain [View] with the
 * rounded-rectangle [R.drawable.isle_pill] background: pure black
 * `#000000`, rounded pill, exactly the snapshot rect — no text, no
 * border, no glow), the compact music pill (track + play/pause), and the
 * expanded music card. The one exception to "no border" (v0.3.1): while
 * the Otto Isle Settings screen is in the foreground
 * ([IsleStateHolder.settingsPreviewActive]) every state swaps to a
 * preview drawable variant with a thin light outline, so the black pill
 * is visible against the black Settings background while its size and
 * position are adjusted. The outline is preview-only — outside Settings
 * the island is exactly pure black, no border, glow, or colour. The
 * expanded card carries 64dp art, track + artist, seek bar, controls.
 * A plain View on purpose: the pill needs no composition, and a
 * ComposeView on a service context is a crash suspect (v0.1.0 device
 * gate) — the music views are plain Views for the same reason.
 *
 * The window is exactly island-sized in every state, so touch is
 * island-only by construction: everything else passes through, and a
 * swipe down from the top for the notification shade is never blocked.
 * The expanded window additionally watches for outside touches
 * ([WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH]) so a tap
 * outside the card collapses it.
 *
 * State is the Rust core's state machine ([IsleStateMachine]) plus the
 * activity set ([IsleIslandSet]): music arriving drives
 * ActivityStarted → Compact, music ending drives ActivityEnded → Idle,
 * and the set applies the decided priority order (Calls > Timer >
 * Navigation > Music > Recording) — in Build 2 only music is ever in
 * the set, so the primary is music whenever a track is live. The
 * controller never decides a transition or a priority itself; an illegal
 * transition is logged, never fatal.
 *
 * Morphs between states animate the window rect over the Rust spring
 * curve ([isleSpringCurve], 275ms, critically damped — no big bounce),
 * sampled once per animation, while the new content fades in.
 *
 * Failure policy (v0.1.1): the island degrades, it never kills the
 * service. A missing stored cutout, a native load/call failure, or an
 * overlay-add failure is logged, recorded in [IsleStateHolder.lastFailure],
 * and [show] returns without adding the window — the foreground service is
 * only started after a successful addView, so a failed show starts
 * nothing. There is deliberately NO fallback geometry: a guessed rect is
 * exactly what drew the pill in the wrong place in v0.1.0, so with no
 * stored cutout the island draws nothing.
 *
 * Kotlin owns no decision logic here: no priority, no classification, no
 * timer math, no animation physics — only snapshot calls and drawing.
 * No timer, notification preview, call, navigation, recording, transient
 * alert, or split island in this build.
 */
class IsleOverlayController(private val context: Context) {

    companion object {
        private const val TAG = "IsleOverlayController"
        /** Spring-curve samples taken once per morph animation. */
        private const val SPRING_CURVE_STEPS = 30u
        /** Morph duration, ms — the Rust spring's duration (250–300ms). */
        private const val MORPH_DURATION_MS = 275
        /** A downward swipe must travel this far (dp) to expand. */
        private const val SWIPE_DOWN_DP = 24
        /** Compact pill side margins: never wider than the screen minus this, each side. */
        private const val COMPACT_MARGIN_DP = 24
        /** Seek position ticker interval while expanded and playing. */
        private const val TICKER_INTERVAL_MS = 1000L
    }

    private val windowManager =
        context.getSystemService(Context.WINDOW_SERVICE) as WindowManager
    private val mainHandler = Handler(Looper.getMainLooper())
    private val density = context.resources.displayMetrics.density
    private val screenWidthPx = context.resources.displayMetrics.widthPixels

    private var rootView: FrameLayout? = null
    private var windowParams: WindowManager.LayoutParams? = null
    /** The window rect as last laid out (morph animations update it per frame). */
    private var currentRect: Rect? = null
    /** The idle pill rect from the core snapshot. */
    private var idleRect: Rect? = null
    private var stateMachine: IsleStateMachine? = null
    private var islandSet: IsleIslandSet? = null
    private var currentMusic: MusicSnapshot? = null
    private var compactView: IsleMusicViews.CompactMusicView? = null
    private var expandedView: IsleMusicViews.ExpandedMusicView? = null
    private var windowAnimator: ValueAnimator? = null
    /** True while the user is dragging the seek bar: the ticker must not fight them. */
    private var seeking = false
    /**
     * The island's current logical background shape: false = pill (idle
     * and compact), true = card (expanded). Tracked so the Settings
     * preview outline can swap the root background between the normal
     * and preview drawable variants without touching content or rect.
     */
    private var currentBackgroundIsCard = false

    private val gestureDetector = GestureDetector(context, IsleGestureListener())

    /** The music feed publishes on the listener service's thread; all overlay work is main-thread. */
    private val musicListener: (MusicSnapshot?) -> Unit = { snapshot ->
        mainHandler.post { onMusicUpdate(snapshot) }
    }

    /**
     * Watches the Settings store for manual pill-geometry changes (Build 3).
     * The listener fires on the thread that saved the change, so the
     * refresh is posted to the main thread. Registered in [show],
     * unregistered in [hide]; a geometry change while the overlay is
     * hidden is picked up by the next [show] anyway.
     */
    private val geometryListener =
        SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
            if (key == IsleSettingsStore.KEY_GEOMETRY) {
                mainHandler.post { refreshGeometry() }
            }
        }

    /**
     * Watches the Settings preview flag (v0.3.1): while the Settings
     * screen is in the foreground the island shows a thin light outline
     * in every state. The flag may flip on any thread, so the background
     * swap is posted to the main thread. Registered in [show],
     * unregistered in [hide]; [show] also syncs from the holder, so an
     * overlay that starts while Settings is already open gets the
     * outline from its first frame.
     */
    private val settingsPreviewListener: () -> Unit = {
        mainHandler.post { applyPreviewBackground() }
    }

    private val positionTicker = object : Runnable {
        override fun run() {
            tickPosition()
            // Keep ticking only while the expanded view is up and playing;
            // a fresh music update restarts the ticker when playback resumes.
            if (expandedView != null && currentMusic?.playing == true) {
                mainHandler.postDelayed(this, TICKER_INTERVAL_MS)
            }
        }
    }

    private inner class IsleGestureListener : GestureDetector.SimpleOnGestureListener() {
        // onDown must return true or the detector drops the gesture and
        // no tap / long-press / fling is ever reported.
        override fun onDown(e: MotionEvent): Boolean = true

        override fun onSingleTapConfirmed(e: MotionEvent): Boolean {
            onPillTap()
            return true
        }

        override fun onLongPress(e: MotionEvent) {
            onPillLongPress()
        }

        override fun onFling(
            e1: MotionEvent?,
            e2: MotionEvent,
            velocityX: Float,
            velocityY: Float,
        ): Boolean {
            if (e1 != null && velocityY > 0 && e2.y - e1.y > swipeDownThresholdPx()) {
                onSwipeDown()
                return true
            }
            return false
        }

        override fun onScroll(
            e1: MotionEvent?,
            e2: MotionEvent,
            distanceX: Float,
            distanceY: Float,
        ): Boolean {
            // A slow downward drag has no fling velocity; expand once it
            // has travelled far enough. expand() is idempotent, so the
            // repeated scroll events of one drag are harmless.
            if (e1 != null && e2.y - e1.y > swipeDownThresholdPx()) {
                onSwipeDown()
                return true
            }
            return false
        }
    }

    private fun swipeDownThresholdPx(): Float = SWIPE_DOWN_DP * density

    /** Show the overlay window, then start the foreground service (Android 15 rule). */
    fun show() {
        if (rootView != null) return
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
        currentBackgroundIsCard = false
        val root = FrameLayout(context).apply {
            // Preview variant if Settings is already open (v0.3.1).
            setBackgroundResource(backgroundRes(isCard = false))
            setOnTouchListener { _, event -> onRootTouch(event) }
        }
        try {
            windowManager.addView(root, params)
        } catch (e: Throwable) {
            Log.w(TAG, "Could not add overlay window", e)
            IsleStateHolder.recordFailure(
                "Island could not start: overlay window could not be added", e,
            )
            return
        }
        rootView = root
        windowParams = params
        val rect = Rect(
            snapshot.pillLeftPx,
            snapshot.pillTopPx,
            snapshot.pillRightPx,
            snapshot.pillBottomPx,
        )
        currentRect = Rect(rect)
        idleRect = Rect(rect)
        IsleStateHolder.lastSnapshot = snapshot
        IsleStateHolder.overlayVisible = true
        IsleStateHolder.lastFailure = null
        Log.i(TAG, "Overlay visible at [${snapshot.pillLeftPx},${snapshot.pillTopPx} - " +
            "${snapshot.pillRightPx},${snapshot.pillBottomPx}]")
        // The native core is proven loaded by the snapshot call above, so
        // the state machine and island set construct here. If they ever
        // fail, the island degrades to the idle pill: music updates check
        // for null and return early. Logged only — the pill itself works,
        // so no failure line on the onboarding screen for this.
        try {
            stateMachine = IsleStateMachine()
            islandSet = IsleIslandSet()
            stateMachine?.transition(IsleStateEvent.SHOW)
        } catch (e: Throwable) {
            Log.w(TAG, "Rust state machine unavailable; island stays idle-only", e)
            stateMachine = null
            islandSet = null
        }
        // Subscribe to the music feed and sync whatever is already
        // playing: kill-and-relaunch mid-track re-syncs from the live
        // session, never from a stored track.
        IsleMusicState.addListener(musicListener)
        IsleMusicState.current?.let { live -> mainHandler.post { onMusicUpdate(live) } }
        // Watch for manual pill-geometry changes from Settings (Build 3):
        // a slider drag refreshes the island live, with no relaunch.
        IsleSettingsStore.sharedPreferences(context)
            .registerOnSharedPreferenceChangeListener(geometryListener)
        // Watch the Settings preview flag (v0.3.1) and sync from the
        // holder now, in case it flipped between the root's creation
        // above and this registration.
        IsleStateHolder.addSettingsPreviewListener(settingsPreviewListener)
        applyPreviewBackground()
        // Android 15 rule: the overlay window is visible NOW, so the
        // foreground service may start. Never the reverse order.
        IsleForegroundService.start(context)
    }

    /** Remove the overlay window and stop the foreground service. */
    fun hide() {
        val root = rootView ?: return
        rootView = null
        windowParams = null
        currentRect = null
        idleRect = null
        stateMachine = null
        islandSet = null
        currentMusic = null
        compactView = null
        expandedView = null
        windowAnimator?.cancel()
        windowAnimator = null
        stopPositionTicker()
        IsleMusicState.removeListener(musicListener)
        IsleSettingsStore.sharedPreferences(context)
            .unregisterOnSharedPreferenceChangeListener(geometryListener)
        IsleStateHolder.removeSettingsPreviewListener(settingsPreviewListener)
        currentBackgroundIsCard = false
        IsleStateHolder.overlayVisible = false
        try {
            windowManager.removeView(root)
        } catch (e: Exception) {
            Log.w(TAG, "Could not remove overlay window", e)
        }
        IsleForegroundService.stop(context)
    }

    // -- music feed -------------------------------------------------------

    /**
     * One now-playing update from the listener service. Drives the Rust
     * state machine and island set; the controller only renders what the
     * core says.
     *
     * Music arriving while idle → ActivityStarted → Compact. A track or
     * playback change while compact/expanded updates the shown view in
     * place. Music ending while expanded collapses first, then ends the
     * activity — the machine's (Expanded, ActivityEnded) step lands in
     * Compact, and a second end would be needed to reach Idle, so the
     * collapse is driven explicitly.
     */
    private fun onMusicUpdate(snapshot: MusicSnapshot?) {
        val machine = stateMachine ?: return
        val set = islandSet ?: return
        if (rootView == null) return
        currentMusic = snapshot
        if (snapshot == null) {
            // Music stopped: clear the set entry and drive the machine home.
            try {
                set.remove(IsleKind.MUSIC)
            } catch (e: Throwable) {
                Log.w(TAG, "Island set remove failed", e)
            }
            stopPositionTicker()
            when (machine.state()) {
                IsleState.EXPANDED -> {
                    transition(IsleStateEvent.COLLAPSE)
                    transition(IsleStateEvent.ACTIVITY_ENDED)
                    showIdle(animated = true)
                }
                IsleState.COMPACT -> {
                    transition(IsleStateEvent.ACTIVITY_ENDED)
                    showIdle(animated = true)
                }
                else -> {
                    // Already idle or hidden; nothing to show.
                }
            }
            return
        }
        // Music live: (re-)add the entry — a re-add replaces the old
        // track, it never duplicates the slot — and drive to Compact
        // when idle.
        try {
            set.add(IsleKind.MUSIC, snapshot.track, snapshot.owningPackage)
        } catch (e: Throwable) {
            Log.w(TAG, "Island set add failed", e)
        }
        when (machine.state()) {
            IsleState.IDLE -> {
                if (transition(IsleStateEvent.ACTIVITY_STARTED)) {
                    showCompact(snapshot, animated = true)
                }
            }
            IsleState.COMPACT -> updateCompactContent(snapshot)
            IsleState.EXPANDED -> updateExpandedContent(snapshot)
            else -> {
                // Hidden: ignore until shown; show() re-syncs on start.
            }
        }
    }

    private fun transition(event: IsleStateEvent): Boolean {
        return try {
            stateMachine?.transition(event) == true
        } catch (e: Throwable) {
            Log.w(TAG, "Island transition $event failed", e)
            false
        }
    }

    // -- gestures ---------------------------------------------------------

    /**
     * The root's touch listener. It only ever sees touches no child
     * consumed — taps on the play/pause button or a seek-bar drag never
     * reach it — plus ACTION_OUTSIDE events when the expanded window
     * watches for them.
     */
    private fun onRootTouch(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_OUTSIDE) {
            // Tap outside the expanded card collapses it.
            if (stateMachine?.state() == IsleState.EXPANDED) {
                collapse()
            }
            return true
        }
        return gestureDetector.onTouchEvent(event)
    }

    /** Tap the pill: open the app behind the current activity. */
    private fun onPillTap() {
        if (currentMusic != null) {
            IsleMusicControls.openOwningApp(context)
        }
    }

    /** Long-press expands or collapses. Idle has nothing to expand. */
    private fun onPillLongPress() {
        when (stateMachine?.state()) {
            IsleState.COMPACT -> expand()
            IsleState.EXPANDED -> collapse()
            else -> {
                // Idle: nothing to expand.
            }
        }
    }

    /** Swipe down expands. Already expanded, or idle, it does nothing. */
    private fun onSwipeDown() {
        if (stateMachine?.state() == IsleState.COMPACT) {
            expand()
        }
    }

    private fun expand() {
        val machine = stateMachine ?: return
        if (machine.state() != IsleState.COMPACT) return
        val snapshot = currentMusic ?: return
        if (!transition(IsleStateEvent.EXPAND)) return
        showExpanded(snapshot, animated = true)
    }

    private fun collapse() {
        val machine = stateMachine ?: return
        if (machine.state() != IsleState.EXPANDED) return
        val snapshot = currentMusic ?: return
        if (!transition(IsleStateEvent.COLLAPSE)) return
        showCompact(snapshot, animated = true)
    }

    // -- states -----------------------------------------------------------

    private fun showIdle(animated: Boolean) {
        val idle = idleRect ?: return
        compactView = null
        expandedView = null
        stopPositionTicker()
        morphTo(
            target = idle,
            isCard = false,
            child = null,
            animated = animated,
            watchOutsideTouch = false,
        )
    }

    private fun showCompact(snapshot: MusicSnapshot, animated: Boolean) {
        val idle = idleRect ?: return
        val view = IsleMusicViews.buildCompact(context, snapshot) {
            IsleMusicControls.togglePlayPause()
        }
        compactView = view
        expandedView = null
        stopPositionTicker()
        val target = compactRect(view, idle)
        morphTo(
            target = target,
            isCard = false,
            child = view.root,
            animated = animated,
            watchOutsideTouch = false,
        )
    }

    private fun showExpanded(snapshot: MusicSnapshot, animated: Boolean) {
        val idle = idleRect ?: return
        val view = IsleMusicViews.buildExpanded(
            context = context,
            snapshot = snapshot,
            onTogglePlayPause = { IsleMusicControls.togglePlayPause() },
            onPrevious = { IsleMusicControls.previous() },
            onNext = { IsleMusicControls.next() },
            onSeekStart = { seeking = true },
            onSeekStop = { positionMs -> onSeekFinished(positionMs) },
        )
        expandedView = view
        compactView = null
        val target = expandedRect(view)
        morphTo(
            target = target,
            isCard = true,
            child = view.root,
            animated = animated,
            watchOutsideTouch = true,
        )
        startPositionTicker()
        tickPosition()
    }

    /** Refresh the compact pill in place; the width follows the track text. */
    private fun updateCompactContent(snapshot: MusicSnapshot) {
        val view = compactView ?: return
        view.update(snapshot)
        // A morph owns the rect while it runs; the next update catches
        // any resize once it has finished.
        if (windowAnimator != null) return
        val idle = idleRect ?: return
        val target = compactRect(view, idle)
        if (target != currentRect) {
            applyWindowRect(target)
        }
    }

    /** Refresh the expanded card in place and restart the position ticker. */
    private fun updateExpandedContent(snapshot: MusicSnapshot) {
        val view = expandedView ?: return
        view.update(snapshot)
        if (snapshot.playing) {
            startPositionTicker()
        } else {
            stopPositionTicker()
        }
        tickPosition()
    }

    /**
     * A seek finished: clamp through the Rust core, send it to the player,
     * and update the local snapshot optimistically so the thumb stays
     * where the finger left it until the next MediaSession callback
     * corrects it.
     */
    private fun onSeekFinished(positionMs: Long) {
        seeking = false
        val snapshot = currentMusic ?: return
        val clamped = try {
            isleMediaSeekClamped(positionMs.toULong(), snapshot.durationMs.toULong()).toLong()
        } catch (e: Throwable) {
            Log.w(TAG, "Seek clamp failed; using the dragged position", e)
            positionMs
        }
        IsleMusicControls.seekTo(clamped)
        currentMusic = snapshot.copy(
            positionMs = clamped,
            updatedAtMs = SystemClock.elapsedRealtime(),
        )
        tickPosition()
    }

    // -- position ticker --------------------------------------------------

    private fun startPositionTicker() {
        mainHandler.removeCallbacks(positionTicker)
        mainHandler.postDelayed(positionTicker, TICKER_INTERVAL_MS)
    }

    private fun stopPositionTicker() {
        mainHandler.removeCallbacks(positionTicker)
    }

    /** One seek-bar tick: the live Rust position, never while dragging. */
    private fun tickPosition() {
        val view = expandedView ?: return
        val snapshot = currentMusic ?: return
        if (!snapshot.playing || seeking) return
        val position = try {
            isleMediaPositionNow(
                snapshot.positionMs.toULong(),
                snapshot.durationMs.toULong(),
                snapshot.playing,
                snapshot.updatedAtMs.toULong(),
                SystemClock.elapsedRealtime().toULong(),
            ).toLong()
        } catch (e: Throwable) {
            Log.w(TAG, "Live position failed; using the last observation", e)
            snapshot.positionMs
        }
        view.setSeekPosition(position)
    }

    // -- geometry ---------------------------------------------------------

    /**
     * The compact pill rect: the content's measured width (capped at the
     * screen minus 24dp each side), the idle pill's height, centred on
     * the cutout centre, at the idle pill's top — one shape stretching
     * sideways, never down over Otto's UI.
     */
    private fun compactRect(view: IsleMusicViews.CompactMusicView, idle: Rect): Rect {
        val maxWidth = screenWidthPx - (2 * (COMPACT_MARGIN_DP * density)).roundToInt()
        val widthSpec = View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED)
        val heightSpec = View.MeasureSpec.makeMeasureSpec(idle.height(), View.MeasureSpec.EXACTLY)
        view.root.measure(widthSpec, heightSpec)
        val width = view.root.measuredWidth.coerceIn(1, maxWidth)
        val centreX = (idle.left + idle.right) / 2
        val left = (centreX - width / 2).coerceIn(0, (screenWidthPx - width).coerceAtLeast(0))
        return Rect(left, idle.top, left + width, idle.top + idle.height())
    }

    /**
     * The expanded card rect: screen width minus 24dp total (12dp each
     * side), centred, top aligned with the idle pill — the card drops
     * from the pill. Height is the content height capped at 200dp.
     */
    private fun expandedRect(view: IsleMusicViews.ExpandedMusicView): Rect {
        val idle = idleRect ?: return Rect(0, 0, 0, 0)
        val width = try {
            isleExpandedWidthPx(screenWidthPx, density)
        } catch (e: Throwable) {
            Log.w(TAG, "Expanded width failed; using screen minus 24dp", e)
            screenWidthPx - (24 * density).roundToInt()
        }
        val heightCap = try {
            isleExpandedHeightCapPx(density)
        } catch (e: Throwable) {
            Log.w(TAG, "Expanded height cap failed; using 200dp", e)
            (200 * density).roundToInt()
        }
        val widthSpec = View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY)
        val heightSpec = View.MeasureSpec.makeMeasureSpec(heightCap, View.MeasureSpec.AT_MOST)
        view.root.measure(widthSpec, heightSpec)
        val height = view.root.measuredHeight.coerceIn(1, heightCap)
        val left = (screenWidthPx - width) / 2
        return Rect(left, idle.top, left + width, idle.top + height)
    }

    // -- morph animation --------------------------------------------------

    /**
     * Morph the window from its current rect to the target, swapping the
     * content and background at the start: the new content fades in as
     * the window stretches along the Rust spring curve (sampled once —
     * no per-frame FFI), so the island reads as one shape stretching
     * rather than a new window popping in. With `animated = false` the
     * rect applies immediately.
     */
    private fun morphTo(
        target: Rect,
        isCard: Boolean,
        child: View?,
        animated: Boolean,
        watchOutsideTouch: Boolean,
    ) {
        val root = rootView ?: return
        val from = currentRect ?: target
        windowAnimator?.cancel()
        windowAnimator = null
        root.removeAllViews()
        if (child != null) {
            child.alpha = 0f
            root.addView(child)
        }
        currentBackgroundIsCard = isCard
        root.setBackgroundResource(backgroundRes(isCard))
        applyWindowFlags(watchOutsideTouch)
        if (!animated || from == target) {
            applyWindowRect(target)
            child?.alpha = 1f
            return
        }
        val curve = springCurve()
        val animator = ValueAnimator.ofFloat(0f, 1f).apply {
            duration = MORPH_DURATION_MS.toLong()
            addUpdateListener { animation ->
                val t = (animation.animatedValue as Float).coerceIn(0f, 1f)
                val p = sampleCurve(curve, t)
                applyWindowRect(lerpRect(from, target, p))
                child?.alpha = p
            }
            addListener(object : AnimatorListenerAdapter() {
                override fun onAnimationEnd(animation: Animator) {
                    applyWindowRect(target)
                    child?.alpha = 1f
                    if (windowAnimator === animation) windowAnimator = null
                }

                override fun onAnimationCancel(animation: Animator) {
                    // Interrupted by a newer morph: leave the rect where
                    // the last frame put it — the new morph starts there.
                    child?.alpha = 1f
                    if (windowAnimator === animation) windowAnimator = null
                }
            })
        }
        windowAnimator = animator
        animator.start()
    }

    /**
     * The root background for a logical shape: the pure-black drawable
     * normally, or its preview-outline variant while the Settings screen
     * is in the foreground (v0.3.1). Read from the holder at call time,
     * so every morph and every [show] picks the variant for the flag's
     * current value.
     */
    private fun backgroundRes(isCard: Boolean): Int =
        if (IsleStateHolder.settingsPreviewActive) {
            if (isCard) R.drawable.isle_card_preview else R.drawable.isle_pill_preview
        } else {
            if (isCard) R.drawable.isle_card else R.drawable.isle_pill
        }

    /**
     * Re-apply the root background for the current shape after the
     * Settings preview flag flips: swaps only the drawable variant —
     * content, rect, and any in-flight morph are untouched. Main thread
     * only (the listener posts here).
     */
    private fun applyPreviewBackground() {
        val root = rootView ?: return
        root.setBackgroundResource(backgroundRes(currentBackgroundIsCard))
    }

    /** The Rust spring curve, sampled once per animation. Linear fallback. */
    private fun springCurve(): List<Float> {
        return try {
            isleSpringCurve(MORPH_DURATION_MS.toUInt(), SPRING_CURVE_STEPS)
        } catch (e: Throwable) {
            Log.w(TAG, "Spring curve failed; using a linear ramp", e)
            val steps = SPRING_CURVE_STEPS.toInt()
            List(steps) { i -> i.toFloat() / (steps - 1) }
        }
    }

    /** Linear interpolation on a sampled curve (the curve is monotonic). */
    private fun sampleCurve(curve: List<Float>, t: Float): Float {
        if (curve.isEmpty()) return t
        if (curve.size == 1) return curve[0]
        val pos = t * (curve.size - 1)
        val index = pos.toInt().coerceIn(0, curve.size - 2)
        val frac = pos - index
        return (curve[index] + (curve[index + 1] - curve[index]) * frac).coerceIn(0f, 1f)
    }

    private fun lerpRect(from: Rect, to: Rect, p: Float): Rect {
        fun lerp(a: Int, b: Int): Int = (a + (b - a) * p).roundToInt()
        return Rect(
            lerp(from.left, to.left),
            lerp(from.top, to.top),
            lerp(from.right, to.right),
            lerp(from.bottom, to.bottom),
        )
    }

    /** Move/resize the window to exactly this rect. */
    private fun applyWindowRect(rect: Rect) {
        val root = rootView ?: return
        val params = windowParams ?: return
        currentRect = Rect(rect)
        params.x = rect.left
        params.y = rect.top
        params.width = rect.width()
        params.height = rect.height()
        try {
            windowManager.updateViewLayout(root, params)
        } catch (e: Exception) {
            Log.w(TAG, "Could not move the island window", e)
        }
    }

    /** Toggle outside-touch watching (expanded only) without moving the window. */
    private fun applyWindowFlags(watchOutsideTouch: Boolean) {
        val root = rootView ?: return
        val params = windowParams ?: return
        params.flags = if (watchOutsideTouch) {
            params.flags or WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH
        } else {
            params.flags and WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH.inv()
        }
        try {
            windowManager.updateViewLayout(root, params)
        } catch (e: Exception) {
            Log.w(TAG, "Could not update the island window flags", e)
        }
    }

    /**
     * Live geometry refresh (Build 3): the Settings sliders wrote a new
     * manual pill geometry, so recompute the idle rect from the stored
     * cutout + new geometry and apply it for the current state.
     *
     * Idle applies the new idle rect IMMEDIATELY — no morph, so a slider
     * drag reads as the pill following the finger. Compact recomputes its
     * rect from the new idle rect (same [compactRect] as a fresh show);
     * Expanded recomputes its rect the same way. Any in-flight morph is
     * cancelled first so the new rect applies cleanly.
     *
     * On any native-call failure the old rect is kept: [snapshotForCutout]
     * already logged and recorded the failure, and a guessed rect is never
     * drawn.
     */
    private fun refreshGeometry() {
        if (rootView == null) return
        val snapshot = snapshotForCutout() ?: run {
            Log.w(TAG, "Geometry refresh failed; keeping the current island rect")
            return
        }
        if (!snapshot.visible) return
        val newIdle = Rect(
            snapshot.pillLeftPx,
            snapshot.pillTopPx,
            snapshot.pillRightPx,
            snapshot.pillBottomPx,
        )
        if (newIdle.width() <= 0 || newIdle.height() <= 0) {
            Log.w(TAG, "Geometry refresh gave an empty pill rect; keeping the current rect")
            return
        }
        IsleStateHolder.lastSnapshot = snapshot
        idleRect = Rect(newIdle)
        // Cancel any in-flight morph: its end listener would re-apply the
        // old target over the new rect.
        windowAnimator?.cancel()
        windowAnimator = null
        when (stateMachine?.state()) {
            IsleState.IDLE -> applyWindowRect(newIdle)
            IsleState.COMPACT -> {
                val view = compactView
                if (view != null) {
                    applyWindowRect(compactRect(view, newIdle))
                } else {
                    applyWindowRect(newIdle)
                }
            }
            IsleState.EXPANDED -> {
                val view = expandedView
                if (view != null) {
                    applyWindowRect(expandedRect(view))
                } else {
                    applyWindowRect(newIdle)
                }
            }
            else -> {
                // No state machine (idle-only fallback) or hidden: the
                // idle rect is the safe target either way.
                applyWindowRect(newIdle)
            }
        }
    }

    /**
     * Reads the stored app-window cutout and status-bar height and asks
     * the core for the idle snapshot, with the stored manual pill geometry
     * ([IsleSettingsStore.loadGeometry]): no stored geometry means the
     * automatic cutout geometry. Returns null only when no geometry
     * at all could be read (the caller then shows nothing rather than
     * guessing).
     *
     * The cutout comes from [IsleCutoutStore], measured by MainActivity
     * from the app window — never from this service's window metrics:
     * `windowManager.currentWindowMetrics` does not give the true
     * on-screen cutout position on the Pixel 10a, and the rect it
     * returned drew the idle pill well below the hole in v0.1.0. Screen
     * size and density come from the service context's display metrics
     * (full display size — safe for clamping); the cutout itself and the
     * status-bar height are the stored app-window values.
     *
     * No stored rect (the app has never run, or never measured one) means
     * no pill: the failure is recorded in [IsleStateHolder.lastFailure]
     * so it surfaces on the onboarding screen, and the service stays
     * alive with no island.
     *
     * The native call is guarded: a library-load or call failure
     * (UnsatisfiedLinkError, Error, anything else) is logged and recorded
     * in [IsleStateHolder.lastFailure] instead of escaping — the service
     * must survive a native core that will not load on-device.
     */
    private fun snapshotForCutout(): IsleSnapshot? {
        val stored = IsleCutoutStore.load(context)
        if (stored == null) {
            Log.w(TAG, "No stored cutout rect from the app window; overlay not shown")
            IsleStateHolder.recordFailure(
                "Island could not start: open Otto Isle once so it can measure your camera cutout",
                IllegalStateException("no stored cutout rect"),
            )
            return null
        }
        if (stored.statusBarHeightPx <= 0) {
            Log.w(TAG, "Stored status-bar height is ${stored.statusBarHeightPx}; overlay not shown")
            IsleStateHolder.recordFailure(
                "Island could not start: open Otto Isle once so it can measure your camera cutout",
                IllegalStateException("stored status-bar height ${stored.statusBarHeightPx}"),
            )
            return null
        }
        val displayMetrics = context.resources.displayMetrics
        val density = displayMetrics.density
        val screenWidth = displayMetrics.widthPixels
        val screenHeight = displayMetrics.heightPixels
        val cutoutRect = stored.rect
        val statusBarHeight = stored.statusBarHeightPx
        // Sanity-check against the screen (PLAN §6): some skins pad the
        // cutout rect. The core clamps the pill to the status bar; a
        // cutout taller than the whole screen is not a cutout at all.
        if (cutoutRect.height() > screenHeight || cutoutRect.width() > screenWidth) {
            Log.w(TAG, "Stored cutout rect $cutoutRect is implausible for a " +
                "${screenWidth}x$screenHeight screen; ignoring it")
            IsleStateHolder.recordFailure(
                "Island could not start: stored cutout does not fit this screen",
                IllegalStateException("stored cutout $cutoutRect implausible"),
            )
            return null
        }
        return try {
            isleSnapshotForCutoutWithGeometry(
                cutoutLeft = cutoutRect.left,
                cutoutTop = cutoutRect.top,
                cutoutRight = cutoutRect.right,
                cutoutBottom = cutoutRect.bottom,
                statusBarHeightPx = statusBarHeight,
                screenWidthPx = screenWidth,
                screenHeightPx = screenHeight,
                density = density,
                geometry = IsleSettingsStore.loadGeometry(context),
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
