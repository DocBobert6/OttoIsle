package app.otto.isle

import android.content.ComponentName
import android.content.Context
import android.graphics.Bitmap
import android.media.MediaMetadata
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.os.SystemClock
import android.service.notification.NotificationListenerService
import android.util.Log
import app.otto.isle.core.isleAccentColorFromPixels
import kotlin.math.roundToInt

/**
 * Now-playing feed (Build 2, PLAN §7 Phase 2).
 *
 * A `NotificationListenerService` is the token Android requires for
 * `MediaSessionManager.getActiveSessions`: the system only shares the
 * live media sessions with an enabled notification listener. That is the
 * whole reason this service exists in this build — it reads no
 * notifications (that is Build 4) and shows no notification previews.
 * If notification access is refused, the system never connects this
 * service and music stays off; the island does not nag.
 *
 * Flow: on connect, register for active-session changes and sync from
 * the live sessions. Every active session gets a `MediaController`
 * callback; any metadata or playback change re-picks the session to show
 * and republishes a fresh [MusicSnapshot] to [IsleMusicState]. The pick
 * prefers a playing session with a title, else any live session with a
 * title. "Live" means playing, paused, or buffering with a track title:
 * a paused track still shows (so it can be resumed from the pill); a
 * stopped session, a session with no title, or no session at all means
 * no music, and the island returns to idle.
 *
 * No state is persisted: on kill-and-relaunch the service re-syncs from
 * the live session, so a stale track can never survive a restart.
 *
 * The album art is downsampled to at most 512px for display and to 64x64
 * for the accent sample; the dominant colour is computed by the Rust core
 * ([isleAccentColorFromPixels]) so the colour is a Rust-owned snapshot
 * value, not a Kotlin guess. A failure there falls back to no accent
 * (white icons only) — it never breaks the feed.
 *
 * Nothing here crashes on a dead session: every binder call is guarded,
 * and a failure just republishes "no music".
 */
class IsleMusicListenerService : NotificationListenerService() {

    companion object {
        private const val TAG = "IsleMusicListenerService"
        /** Art is stored at most this wide/tall for display in the island. */
        private const val MAX_ART_SIDE_PX = 512
        /** Accent sample grid: the core's histogram runs on this many pixels. */
        private const val ACCENT_SAMPLE_PX = 64
    }

    private val sessionManager: MediaSessionManager by lazy {
        getSystemService(Context.MEDIA_SESSION_SERVICE) as MediaSessionManager
    }

    private val sessionsListener =
        MediaSessionManager.OnActiveSessionsChangedListener { controllers ->
            onSessionsChanged(controllers)
        }

    /** Callbacks currently registered, one per tracked controller. */
    private val controllerCallbacks = mutableMapOf<MediaController, MediaController.Callback>()

    /** The last active-session list, as handed to us by the system. */
    private var activeControllers: List<MediaController> = emptyList()

    /** The metadata art bitmap the accent was last computed from. */
    private var lastArtSource: Bitmap? = null
    private var lastDisplayArt: Bitmap? = null
    private var lastAccentArgb: Int = 0

    private inner class SessionCallback : MediaController.Callback() {
        override fun onMetadataChanged(metadata: MediaMetadata?) {
            republish()
        }

        override fun onPlaybackStateChanged(state: PlaybackState?) {
            republish()
        }

        override fun onSessionDestroyed() {
            // A session died: re-read the live list rather than trusting
            // the old one.
            onSessionsChanged(activeSessionsNow())
        }
    }

    override fun onListenerConnected() {
        super.onListenerConnected()
        Log.i(TAG, "Notification listener connected; following media sessions")
        try {
            sessionManager.addOnActiveSessionsChangedListener(
                sessionsListener,
                ComponentName(this, IsleMusicListenerService::class.java),
            )
            onSessionsChanged(activeSessionsNow())
        } catch (e: Exception) {
            Log.w(TAG, "Could not follow media sessions", e)
            IsleMusicState.update(null)
        }
    }

    override fun onListenerDisconnected() {
        super.onListenerDisconnected()
        Log.i(TAG, "Notification listener disconnected; music off")
        try {
            sessionManager.removeOnActiveSessionsChangedListener(sessionsListener)
        } catch (e: Exception) {
            Log.w(TAG, "Could not unregister the sessions listener", e)
        }
        clearControllerCallbacks()
        activeControllers = emptyList()
        IsleMusicState.update(null)
        IsleMusicControls.setController(null)
    }

    override fun onDestroy() {
        clearControllerCallbacks()
        super.onDestroy()
    }

    private fun activeSessionsNow(): List<MediaController> {
        return try {
            sessionManager.getActiveSessions(
                ComponentName(this, IsleMusicListenerService::class.java),
            )
        } catch (e: Exception) {
            Log.w(TAG, "Could not re-read active sessions", e)
            emptyList()
        }
    }

    /**
     * The active-session list changed. Callbacks are re-registered from
     * scratch every time: `MediaController` has no stable equality, so
     * tracking "the same" controller across two lists is unreliable —
     * dropping all callbacks and registering fresh ones for the current
     * list is cheap (one or two sessions) and cannot leak a stale one.
     */
    private fun onSessionsChanged(controllers: List<MediaController>?) {
        try {
            clearControllerCallbacks()
            activeControllers = controllers.orEmpty()
            for (controller in activeControllers) {
                val callback = SessionCallback()
                controllerCallbacks[controller] = callback
                try {
                    controller.registerCallback(callback)
                } catch (e: Exception) {
                    Log.w(TAG, "Could not follow a media session", e)
                    controllerCallbacks.remove(controller)
                }
            }
            republish()
        } catch (e: Exception) {
            Log.w(TAG, "Active sessions changed handling failed", e)
        }
    }

    private fun clearControllerCallbacks() {
        for ((controller, callback) in controllerCallbacks) {
            try {
                controller.unregisterCallback(callback)
            } catch (e: Exception) {
                // A dead session: nothing to unregister.
            }
        }
        controllerCallbacks.clear()
    }

    /** Pick the session to show: a playing one with a title first, else any live one. */
    private fun pickActive(): MediaController? {
        val withTitle = activeControllers.filter { titleOf(it).isNotEmpty() && isLiveState(it) }
        return withTitle.firstOrNull { isPlaying(it) } ?: withTitle.firstOrNull()
    }

    private fun titleOf(controller: MediaController): String {
        return try {
            controller.metadata?.getString(MediaMetadata.METADATA_KEY_TITLE).orEmpty()
        } catch (e: Exception) {
            ""
        }
    }

    private fun isPlaying(controller: MediaController): Boolean {
        return try {
            controller.playbackState?.state == PlaybackState.STATE_PLAYING
        } catch (e: Exception) {
            false
        }
    }

    private fun isLiveState(controller: MediaController): Boolean {
        return try {
            when (controller.playbackState?.state) {
                PlaybackState.STATE_PLAYING,
                PlaybackState.STATE_PAUSED,
                PlaybackState.STATE_BUFFERING -> true
                else -> false
            }
        } catch (e: Exception) {
            false
        }
    }

    /** Rebuild the snapshot from the picked live session and publish it. */
    private fun republish() {
        try {
            val controller = pickActive()
            val snapshot = controller?.let { buildSnapshot(it) }
            IsleMusicState.update(snapshot)
            IsleMusicControls.setController(if (snapshot != null) controller else null)
        } catch (e: Exception) {
            Log.w(TAG, "Could not publish now-playing state", e)
        }
    }

    /**
     * One snapshot from a live controller, or null when the controller
     * stopped being live between the pick and the read (no title, or a
     * stopped state).
     */
    private fun buildSnapshot(controller: MediaController): MusicSnapshot? {
        val metadata = controller.metadata ?: return null
        val title = metadata.getString(MediaMetadata.METADATA_KEY_TITLE).orEmpty()
        if (title.isEmpty()) return null
        val playbackState = controller.playbackState ?: return null
        val state = playbackState.state
        if (state != PlaybackState.STATE_PLAYING &&
            state != PlaybackState.STATE_PAUSED &&
            state != PlaybackState.STATE_BUFFERING
        ) {
            return null
        }
        val artist = metadata.getString(MediaMetadata.METADATA_KEY_ARTIST).orEmpty()
        val duration = metadata.getLong(MediaMetadata.METADATA_KEY_DURATION).coerceAtLeast(0)
        val position = playbackState.position.coerceAtLeast(0)
        // PlaybackState's last-position-update time is already in the
        // elapsedRealtime time base the Rust position math expects.
        val updatedAt = playbackState.lastPositionUpdateTime
            .takeIf { it > 0 } ?: SystemClock.elapsedRealtime()
        val art = metadata.getBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART)
            ?: metadata.getBitmap(MediaMetadata.METADATA_KEY_ART)
            ?: metadata.getBitmap(MediaMetadata.METADATA_KEY_DISPLAY_ICON)
        val (displayArt, accent) = artForSnapshot(art)
        return MusicSnapshot(
            track = title,
            artist = artist,
            playing = state == PlaybackState.STATE_PLAYING,
            positionMs = position,
            durationMs = duration,
            updatedAtMs = updatedAt,
            hasAlbumArt = art != null,
            artBitmap = displayArt,
            accentColorArgb = accent,
            owningPackage = controller.packageName,
        )
    }

    /**
     * The display art and accent for one metadata art bitmap. The accent
     * is recomputed only when the art itself changes (same reference as
     * last time → cached); a metadata re-publish for the same track does
     * not redo the work.
     */
    private fun artForSnapshot(art: Bitmap?): Pair<Bitmap?, Int> {
        if (art == null) {
            lastArtSource = null
            lastDisplayArt = null
            lastAccentArgb = 0
            return null to 0
        }
        if (art === lastArtSource && lastDisplayArt != null) {
            return lastDisplayArt to lastAccentArgb
        }
        lastArtSource = art
        val display = downsampleForDisplay(art)
        lastDisplayArt = display
        lastAccentArgb = accentFromBitmap(display)
        return display to lastAccentArgb
    }

    /** Downsample art to at most 512px on its longest side for display. */
    private fun downsampleForDisplay(art: Bitmap): Bitmap {
        val longest = maxOf(art.width, art.height)
        if (longest <= MAX_ART_SIDE_PX) return art
        val scale = MAX_ART_SIDE_PX.toFloat() / longest
        return Bitmap.createScaledBitmap(
            art,
            (art.width * scale).roundToInt().coerceAtLeast(1),
            (art.height * scale).roundToInt().coerceAtLeast(1),
            true,
        )
    }

    /** The Rust core's dominant colour for one art bitmap, or 0 (no accent). */
    private fun accentFromBitmap(bitmap: Bitmap): Int {
        return try {
            val sample = if (bitmap.width == ACCENT_SAMPLE_PX &&
                bitmap.height == ACCENT_SAMPLE_PX
            ) {
                bitmap
            } else {
                Bitmap.createScaledBitmap(bitmap, ACCENT_SAMPLE_PX, ACCENT_SAMPLE_PX, true)
            }
            val pixels = IntArray(sample.width * sample.height)
            sample.getPixels(pixels, 0, sample.width, 0, 0, sample.width, sample.height)
            if (sample !== bitmap) {
                sample.recycle()
            }
            isleAccentColorFromPixels(pixels.toList())
        } catch (e: Throwable) {
            Log.w(TAG, "Accent colour failed; using white icons", e)
            0
        }
    }
}
