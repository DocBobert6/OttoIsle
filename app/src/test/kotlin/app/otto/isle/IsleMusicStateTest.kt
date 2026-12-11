package app.otto.isle

import android.graphics.Bitmap
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

/**
 * Music state holder tests (Build 2): publishing, clearing, and listener
 * delivery. The holder is plain Kotlin state — no services, no native
 * calls — so it is testable here; the MediaSession feed itself is proven
 * on the device gate.
 */
@RunWith(AndroidJUnit4::class)
@Config(sdk = [35])
class IsleMusicStateTest {

    private fun snapshot(track: String = "Song", playing: Boolean = true): MusicSnapshot {
        return MusicSnapshot(
            track = track,
            artist = "Band",
            playing = playing,
            positionMs = 5_000,
            durationMs = 180_000,
            updatedAtMs = 1_000,
            hasAlbumArt = true,
            artBitmap = Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888),
            accentColorArgb = 0xFFFF0000.toInt(),
            owningPackage = "com.example.player",
        )
    }

    @After
    fun tearDown() {
        IsleMusicState.update(null)
    }

    @Test
    fun updatePublishesSnapshotAndListenersHearIt() {
        val heard = mutableListOf<MusicSnapshot?>()
        val listener: (MusicSnapshot?) -> Unit = { heard += it }
        IsleMusicState.addListener(listener)
        try {
            val published = snapshot()
            IsleMusicState.update(published)
            assertEquals(published, IsleMusicState.current)
            assertEquals(listOf(published), heard)
        } finally {
            IsleMusicState.removeListener(listener)
        }
    }

    @Test
    fun updateNullClearsMusicAndListenersHearTheClear() {
        IsleMusicState.update(snapshot())
        assertTrue(IsleMusicState.current != null)
        val heard = mutableListOf<MusicSnapshot?>()
        val listener: (MusicSnapshot?) -> Unit = { heard += it }
        IsleMusicState.addListener(listener)
        try {
            IsleMusicState.update(null)
            assertNull(IsleMusicState.current)
            assertEquals(listOf<MusicSnapshot?>(null), heard)
        } finally {
            IsleMusicState.removeListener(listener)
        }
    }

    @Test
    fun removedListenerHearsNothingFurther() {
        val heard = mutableListOf<MusicSnapshot?>()
        val listener: (MusicSnapshot?) -> Unit = { heard += it }
        IsleMusicState.addListener(listener)
        IsleMusicState.removeListener(listener)
        IsleMusicState.update(snapshot())
        assertTrue(heard.isEmpty())
    }

    @Test
    fun snapshotCarriesArtAndAccentForTheIsland() {
        val published = snapshot()
        IsleMusicState.update(published)
        val current = IsleMusicState.current
        assertEquals(true, current?.hasAlbumArt)
        assertTrue(current?.artBitmap != null)
        assertEquals(0xFFFF0000.toInt(), current?.accentColorArgb)
        assertEquals("com.example.player", current?.owningPackage)
    }
}
