package app.otto.isle

import android.app.Application
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

/**
 * Startup gate (mandatory — never remove to get a build green): the app
 * boots, [IsleApplication] is the Application class, and [MainActivity]
 * reaches the resumed state. Wired into CI as testDebugUnitTest.
 *
 * Note: MainActivity's debug diagnostics call isleCoreVersion() only
 * behind a try/catch, so this test does not depend on the native library
 * loading under Robolectric.
 */
@RunWith(AndroidJUnit4::class)
// The app targets SDK 36 but Robolectric 4.15.1 supports a maximum SDK
// of 35 (proven by CI: targetSdkVersion=36 > maxSdkVersion=35), so the
// startup gate runs at SDK 35; lift the pin when Robolectric supports
// SDK 36.
@Config(sdk = [35])
class StartupTest {

    @Test
    fun appStartsAndMainActivityResumes() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        assertTrue(app is IsleApplication)

        val scenario = ActivityScenario.launch(MainActivity::class.java)
        scenario.moveToState(Lifecycle.State.RESUMED)
        scenario.onActivity { activity ->
            assertEquals(Lifecycle.State.RESUMED, activity.lifecycle.currentState)
        }
        scenario.close()
    }
}
