package app.otto.isle

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.Typeface
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.SeekBar
import android.widget.TextView
import androidx.core.content.res.ResourcesCompat
import kotlin.math.roundToInt

/**
 * The music pill views (Build 2, PLAN §3).
 *
 * Plain Android Views, not Compose: the island is hosted by the
 * accessibility service, and a ComposeView on a service context was a
 * crash suspect in the v0.1.0 device gate — the v0.1.1 fix deliberately
 * made the idle pill a plain View. Every view here uses only framework
 * APIs already proven in this tree (View, WindowManager, drawables), and
 * every locked UI decision is honoured exactly: compact is one truncated
 * line plus play/pause; expanded is screen width minus 24dp with a 200dp
 * height cap, 64dp square art left with rounded corners, track + artist,
 * seek bar, and prev/play/next; the background stays pure black and the
 * only colour is the art-derived accent on the seek bar.
 *
 * The builders take the current [MusicSnapshot] and the tap callbacks;
 * the holders' [CompactMusicView.update] / [ExpandedMusicView.update]
 * refresh the content in place when the track, the playing flag, or the
 * art changes, without rebuilding the view.
 */
object IsleMusicViews {

    private const val COMPACT_MARGIN_DP = 24
    private const val ART_SIZE_DP = 64
    private const val CONTROL_SIZE_DP = 48
    /** Mid-grey secondary text (artist line). Not const: the ARGB int is a narrowing conversion. */
    private val SECONDARY_GREY = 0xFF9E9E9E.toInt()

    private fun Context.dp(value: Int): Int =
        (value * resources.displayMetrics.density).roundToInt()

    private fun satoshiRegular(context: Context): Typeface? {
        return try {
            ResourcesCompat.getFont(context, R.font.satoshi_regular)
        } catch (e: Exception) {
            null
        }
    }

    private fun satoshiMedium(context: Context): Typeface? {
        return try {
            ResourcesCompat.getFont(context, R.font.satoshi_medium)
        } catch (e: Exception) {
            null
        }
    }

    private fun playPauseIcon(playing: Boolean): Int {
        return if (playing) {
            android.R.drawable.ic_media_pause
        } else {
            android.R.drawable.ic_media_play
        }
    }

    /** A white 48dp control button (prev / play-pause / next). */
    private fun controlButton(
        context: Context,
        iconRes: Int,
        onClick: () -> Unit,
    ): ImageView {
        return ImageView(context).apply {
            setImageResource(iconRes)
            // The framework glyphs are tinted white either way: the
            // filter makes the icon white whatever its source colour is.
            setColorFilter(Color.WHITE)
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            layoutParams = LinearLayout.LayoutParams(
                context.dp(CONTROL_SIZE_DP),
                context.dp(CONTROL_SIZE_DP),
            ).apply {
                marginStart = context.dp(8)
                marginEnd = context.dp(8)
            }
            setPadding(context.dp(10), context.dp(10), context.dp(10), context.dp(10))
            isClickable = true
            setOnClickListener { onClick() }
        }
    }

    /**
     * The art slot: the art bitmap clipped to the rounded placeholder
     * outline, or the dark-grey placeholder square when there is no art.
     * The layout never changes size either way.
     */
    fun bindArt(artView: ImageView, bitmap: Bitmap?) {
        if (bitmap == null) {
            artView.setImageBitmap(null)
            artView.setBackgroundResource(R.drawable.isle_art_placeholder)
            artView.clipToOutline = false
        } else {
            // The rounded placeholder is the outline source: the bitmap
            // is clipped to its rounded corners.
            artView.setBackgroundResource(R.drawable.isle_art_placeholder)
            artView.setImageBitmap(bitmap)
            artView.clipToOutline = true
        }
    }

    // -- compact ----------------------------------------------------------

    class CompactMusicView(
        val root: View,
        private val trackView: TextView,
        private val playPauseView: ImageView,
    ) {
        fun update(snapshot: MusicSnapshot) {
            trackView.text = snapshot.track
            // Nested (not inner) class: the object's helpers need the
            // explicit singleton receiver.
            playPauseView.setImageResource(IsleMusicViews.playPauseIcon(snapshot.playing))
        }
    }

    /**
     * Compact pill content: one truncated track line plus play/pause.
     * The track text is capped so the pill never exceeds the screen width
     * minus 24dp on each side; the pill width follows the text.
     */
    fun buildCompact(
        context: Context,
        snapshot: MusicSnapshot,
        onTogglePlayPause: () -> Unit,
    ): CompactMusicView {
        val maxCompactWidth =
            context.resources.displayMetrics.widthPixels - 2 * context.dp(COMPACT_MARGIN_DP)
        val row = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(context.dp(16), 0, context.dp(8), 0)
        }
        val trackView = TextView(context).apply {
            text = snapshot.track
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            typeface = satoshiRegular(context)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            // Button + margins + row padding, so the row never exceeds
            // the compact cap even for a long title.
            val reserved = context.dp(28 + 8 + 16 + 8)
            maxWidth = (maxCompactWidth - reserved).coerceAtLeast(context.dp(48))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            )
        }
        val playPauseView = ImageView(context).apply {
            setImageResource(playPauseIcon(snapshot.playing))
            setColorFilter(Color.WHITE)
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            layoutParams = LinearLayout.LayoutParams(
                context.dp(28),
                context.dp(28),
            ).apply {
                marginStart = context.dp(8)
            }
            setPadding(context.dp(2), context.dp(2), context.dp(2), context.dp(2))
            isClickable = true
            setOnClickListener { onTogglePlayPause() }
        }
        row.addView(trackView)
        row.addView(playPauseView)
        return CompactMusicView(row, trackView, playPauseView)
    }

    // -- expanded ---------------------------------------------------------

    class ExpandedMusicView(
        val root: View,
        private val trackView: TextView,
        private val artistView: TextView,
        private val artView: ImageView,
        val seekBar: SeekBar,
        private val playPauseView: ImageView,
    ) {
        /**
         * Refresh text, art, icon, accent, and seek range in place. The
         * seek position is NOT set here — the controller drives it from
         * the live Rust position math (and never while the user is
         * dragging).
         */
        fun update(snapshot: MusicSnapshot) {
            trackView.text = snapshot.track
            artistView.text = snapshot.artist
            // Nested (not inner) class: the object's helpers need the
            // explicit singleton receiver.
            IsleMusicViews.bindArt(artView, snapshot.artBitmap)
            playPauseView.setImageResource(IsleMusicViews.playPauseIcon(snapshot.playing))
            applyAccent(snapshot.accentColorArgb)
            seekBar.max = snapshot.durationMs.coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
            seekBar.isEnabled = snapshot.durationMs > 0
        }

        /** The accent tints the seek bar / progress only; icons stay white. */
        private fun applyAccent(accentColorArgb: Int) {
            val accent = if (accentColorArgb == 0) Color.WHITE else accentColorArgb
            val tint = ColorStateList.valueOf(accent)
            seekBar.progressTintList = tint
            seekBar.thumbTintList = tint
            seekBar.progressBackgroundTintList =
                ColorStateList.valueOf(Color.rgb(0x33, 0x33, 0x33))
        }

        fun setSeekPosition(positionMs: Long) {
            seekBar.progress = positionMs.coerceIn(0, seekBar.max.toLong()).toInt()
        }
    }

    /**
     * Expanded card content: 64dp square art left with rounded corners,
     * track + artist, seek bar, prev / play-pause / next. The column is
     * about 176dp tall on a 2.625-density screen — under the 200dp cap
     * the controller enforces at measure time.
     */
    fun buildExpanded(
        context: Context,
        snapshot: MusicSnapshot,
        onTogglePlayPause: () -> Unit,
        onPrevious: () -> Unit,
        onNext: () -> Unit,
        onSeekStart: () -> Unit,
        onSeekStop: (Long) -> Unit,
    ): ExpandedMusicView {
        val column = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(context.dp(12), context.dp(12), context.dp(12), context.dp(12))
        }
        val topRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            )
        }
        val artView = ImageView(context).apply {
            layoutParams = LinearLayout.LayoutParams(
                context.dp(ART_SIZE_DP),
                context.dp(ART_SIZE_DP),
            )
            scaleType = ImageView.ScaleType.CENTER_CROP
        }
        bindArt(artView, snapshot.artBitmap)
        val textColumn = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                0,
                ViewGroup.LayoutParams.WRAP_CONTENT,
                1f,
            ).apply {
                marginStart = context.dp(12)
            }
        }
        val trackView = TextView(context).apply {
            text = snapshot.track
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            typeface = satoshiMedium(context)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }
        val artistView = TextView(context).apply {
            text = snapshot.artist
            setTextColor(SECONDARY_GREY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            typeface = satoshiRegular(context)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }
        textColumn.addView(trackView)
        textColumn.addView(artistView)
        topRow.addView(artView)
        topRow.addView(textColumn)

        val seekBar = SeekBar(context).apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply {
                topMargin = context.dp(8)
            }
        }
        seekBar.setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
            override fun onProgressChanged(seekBar: SeekBar, progress: Int, fromUser: Boolean) {
                // The thumb moves natively while dragging; the seek itself
                // fires on release, in onStopTrackingTouch.
            }

            override fun onStartTrackingTouch(seekBar: SeekBar) {
                onSeekStart()
            }

            override fun onStopTrackingTouch(seekBar: SeekBar) {
                onSeekStop(seekBar.progress.toLong())
            }
        })

        val controlsRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply {
                topMargin = context.dp(4)
            }
        }
        val prevView = controlButton(context, android.R.drawable.ic_media_previous, onPrevious)
        val playPauseView = controlButton(
            context,
            playPauseIcon(snapshot.playing),
            onTogglePlayPause,
        )
        val nextView = controlButton(context, android.R.drawable.ic_media_next, onNext)
        controlsRow.addView(prevView)
        controlsRow.addView(playPauseView)
        controlsRow.addView(nextView)

        column.addView(topRow)
        column.addView(seekBar)
        column.addView(controlsRow)

        val view = ExpandedMusicView(column, trackView, artistView, artView, seekBar, playPauseView)
        view.update(snapshot)
        return view
    }
}
