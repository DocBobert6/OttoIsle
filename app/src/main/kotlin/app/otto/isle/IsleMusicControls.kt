package app.otto.isle

import android.content.Context
import android.content.Intent
import android.media.session.MediaController
import android.util.Log

/**
 * Playback controls for the island (Build 2).
 *
 * The listener service owns the active [MediaController] and hands it
 * here; the overlay controller calls these from the pill's buttons and
 * the seek bar. Every call is guarded: a dead session throws (the player
 * died between the callback and the tap) and the island logs it instead
 * of crashing the accessibility service.
 *
 * Nothing here decides anything: the play/pause toggle reads the playing
 * flag from [IsleMusicState], and seek clamping is the Rust core's
 * [app.otto.isle.core.isleMediaSeekClamped]. The next MediaSession
 * callback corrects whatever the island shows.
 */
object IsleMusicControls {

    private const val TAG = "IsleMusicControls"

    @Volatile
    private var controller: MediaController? = null

    fun setController(mediaController: MediaController?) {
        controller = mediaController
    }

    /** Play when paused, pause when playing. No-op when nothing is live. */
    fun togglePlayPause() {
        val mediaController = controller ?: return
        val playing = IsleMusicState.current?.playing == true
        try {
            if (playing) {
                mediaController.transportControls.pause()
            } else {
                mediaController.transportControls.play()
            }
        } catch (e: Exception) {
            Log.w(TAG, "Play/pause failed; the session is probably gone", e)
        }
    }

    fun next() {
        try {
            controller?.transportControls?.skipToNext()
        } catch (e: Exception) {
            Log.w(TAG, "Next failed; the session is probably gone", e)
        }
    }

    fun previous() {
        try {
            controller?.transportControls?.skipToPrevious()
        } catch (e: Exception) {
            Log.w(TAG, "Previous failed; the session is probably gone", e)
        }
    }

    /** Seek to an already-clamped position (the Rust core clamps). */
    fun seekTo(positionMs: Long) {
        try {
            controller?.transportControls?.seekTo(positionMs)
        } catch (e: Exception) {
            Log.w(TAG, "Seek failed; the session is probably gone", e)
        }
    }

    /**
     * Opens the owning music app (tap on the pill). Returns false when
     * there is no app to open — the island then does nothing rather than
     * showing an error.
     */
    fun openOwningApp(context: Context): Boolean {
        val owningPackage = IsleMusicState.current?.owningPackage
            ?: controller?.packageName
            ?: return false
        val intent = context.packageManager.getLaunchIntentForPackage(owningPackage)
            ?: return false
        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return try {
            context.startActivity(intent)
            true
        } catch (e: Exception) {
            Log.w(TAG, "Could not open $owningPackage", e)
            false
        }
    }
}
