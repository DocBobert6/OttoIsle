package app.otto.isle

import android.graphics.Bitmap
import android.util.Log

/**
 * One now-playing observation, as published by [IsleMusicListenerService].
 *
 * This is a plain data snapshot, not a live object: the listener service
 * rebuilds it from the live MediaSession on every callback, and the
 * overlay reads it. Nothing here is persisted — on kill-and-relaunch the
 * listener re-syncs from the live session, so a stale track can never
 * survive a restart.
 *
 * `positionMs` is the playback position at `updatedAtMs`, both in the
 * monotonic `elapsedRealtime` time base: while playing, the live position
 * advances from that observation (the Rust core does the math); while
 * paused it stays frozen.
 *
 * `accentColorArgb` is the dominant colour pulled from the album artwork
 * by the Rust core, as a signed ARGB int (alpha 0xFF), or 0 when there is
 * no art or no usable colour — no art → no accent, white icons only,
 * never a guessed colour.
 */
data class MusicSnapshot(
    val track: String,
    val artist: String,
    val playing: Boolean,
    val positionMs: Long,
    val durationMs: Long,
    val updatedAtMs: Long,
    val hasAlbumArt: Boolean,
    val artBitmap: Bitmap?,
    val accentColorArgb: Int,
    val owningPackage: String,
)

/**
 * The current now-playing snapshot, shared in-process between the
 * listener service (which publishes) and the overlay controller (which
 * renders). `null` means no music is live — the island shows the idle
 * pill.
 *
 * Listeners are invoked on the thread that called [update] (the listener
 * service's callbacks run on the main thread); a listener that touches
 * the UI posts to the main thread itself. A throwing listener is logged
 * and skipped — it never breaks publishing for the others.
 */
object IsleMusicState {

    private const val TAG = "IsleMusicState"

    @Volatile
    var current: MusicSnapshot? = null
        private set

    private val listeners = mutableSetOf<(MusicSnapshot?) -> Unit>()

    @Synchronized
    fun addListener(listener: (MusicSnapshot?) -> Unit) {
        listeners += listener
    }

    @Synchronized
    fun removeListener(listener: (MusicSnapshot?) -> Unit) {
        listeners -= listener
    }

    fun update(snapshot: MusicSnapshot?) {
        current = snapshot
        val copy: List<(MusicSnapshot?) -> Unit>
        synchronized(this) {
            copy = listeners.toList()
        }
        for (listener in copy) {
            try {
                listener(snapshot)
            } catch (e: Exception) {
                Log.w(TAG, "Music listener failed; skipping it", e)
            }
        }
    }
}
