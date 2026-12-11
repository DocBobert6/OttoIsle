package app.otto.isle

import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.PowerManager
import android.provider.Settings
import android.util.Log
import android.view.WindowInsets
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Divider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.app.NotificationManagerCompat
import app.otto.isle.core.isleCoreVersion

/**
 * Launcher activity: the onboarding skeleton (PLAN §7, Build 1).
 *
 * Three permission steps in plain language — Display over other apps,
 * Notification access, Accessibility — plus a battery-optimisation step.
 * Each step shows its reason BEFORE the request, and opens the matching
 * Settings screen; no permission is requested before its reason is shown.
 *
 * Notification access (step 2) now powers music (Build 2): the
 * NotificationListenerService ([IsleMusicListenerService]) is the token
 * Android requires for the live media-session feed. It reads no
 * notifications in this build (that is Build 4). If the step is skipped,
 * music stays off and the island just shows the idle pill — nothing nags.
 * There are no Settings toggles beyond these permission steps, no
 * expanded view beyond music.
 *
 * A diagnostics screen is shown ONLY in debug builds ([BuildConfig.DEBUG]):
 * cutout rect, status-bar height, island state, permission states, and the
 * core version from [isleCoreVersion]. The core call is guarded — if the
 * native library cannot load, diagnostics shows "unavailable" instead of
 * crashing the app.
 */
class MainActivity : ComponentActivity() {

    companion object {
        private const val TAG = "MainActivity"
    }

    /** Bumped in onResume so permission states re-read after a Settings trip. */
    private var refreshTick by mutableIntStateOf(0)

    /**
     * True once the island's two must-have grants (overlay permission AND
     * the accessibility service) have both been held at the same time.
     * Read from [IsleSettingsStore] in onCreate; flips to true in onResume
     * once both are granted, which routes the activity to the Settings
     * screen. Never flips back: a later revocation is shown in Settings,
     * never by re-running the onboarding.
     */
    private var setupComplete by mutableStateOf(false)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setupComplete = IsleSettingsStore.isSetupComplete(this)
        setContent {
            MaterialTheme(
                colorScheme = MaterialTheme.colorScheme.copy(
                    background = Color.Black,
                    surface = Color.Black,
                    onBackground = Color.White,
                    onSurface = Color.White,
                    primary = Color.White,
                    // Buttons use primary as their container and onPrimary
                    // as their label colour: white container, black label.
                    // (v0.1.0 left onPrimary at the light scheme's white,
                    // so the step buttons were white pills with white,
                    // invisible labels.)
                    onPrimary = Color.Black,
                ),
                typography = IsleTypography.materialTypography(),
            ) {
                if (setupComplete) {
                    IsleSettingsScreen(activity = this, refreshTick = refreshTick)
                } else {
                    OnboardingScreen(activity = this, refreshTick = refreshTick)
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        refreshTick++
        // Measure the cutout from this activity's own window and store it
        // for the accessibility service (v0.1.1 device gate — fix 2). The
        // service's window metrics do not give the true on-screen cutout
        // position on the Pixel 10a, so the service reads this stored rect
        // instead. Cheap and idempotent; a missing rect here leaves any
        // previously stored rect untouched.
        captureCutoutFromAppWindow()
        // If the overlay is up but the foreground service was refused
        // earlier (Android 15), retry now that the app is user-visible.
        if (IsleStateHolder.overlayVisible && !IsleForegroundService.isRunning) {
            IsleForegroundService.start(this)
        }
        // Setup completes the first time the two must-have grants are both
        // held: overlay permission AND the accessibility service.
        // Notification access is optional (music just stays off) and
        // battery is a keep-alive nicety — neither gates setup. Once set,
        // the flag is never cleared: a later revocation is shown in
        // Settings instead of re-running the whole onboarding.
        if (!IsleSettingsStore.isSetupComplete(this) &&
            Settings.canDrawOverlays(this) && isAccessibilityServiceEnabled()
        ) {
            IsleSettingsStore.markSetupComplete(this)
            setupComplete = true
        }
        // Settings preview outline (v0.3.1): while the Settings screen is
        // in the foreground the island draws a thin light outline so the
        // black pill is visible on the black Settings background while
        // its size/position sliders are adjusted. Read AFTER the
        // setup-completion check above, so the resume that completes
        // setup (Settings appearing for the first time) turns the
        // outline on, and onboarding never shows it. onPause turns it
        // off — including the pause when a permission row opens a system
        // Settings screen; returning here turns it back on.
        IsleStateHolder.setSettingsPreviewActive(setupComplete)
    }

    override fun onPause() {
        // The Settings screen is no longer in the foreground: the island
        // goes back to exactly pure black, no outline (v0.3.1).
        IsleStateHolder.setSettingsPreviewActive(false)
        super.onPause()
    }

    /**
     * Reads the cutout rect from the app window's [WindowInsets] — the
     * same source the diagnostics screen already uses — and stores it in
     * [IsleCutoutStore] for the service. Does nothing when the insets or
     * the cutout are not available yet; the stored rect is only ever
     * overwritten by a real measurement, never cleared by a missing one.
     */
    private fun captureCutoutFromAppWindow() {
        val insets = window.decorView.rootWindowInsets ?: return
        val cutout = insets.displayCutout?.boundingRects?.firstOrNull() ?: return
        val statusBarHeight = insets.getInsets(WindowInsets.Type.statusBars()).top
        IsleCutoutStore.save(this, cutout, statusBarHeight)
    }

    fun openOverlaySettings() {
        startActivity(
            Intent(
                Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                Uri.parse("package:$packageName"),
            ),
        )
    }

    fun openNotificationSettings() {
        startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
    }

    fun openAccessibilitySettings() {
        startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
    }

    fun openBatterySettings() {
        try {
            startActivity(
                Intent(
                    Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS,
                    Uri.parse("package:$packageName"),
                ),
            )
        } catch (e: ActivityNotFoundException) {
            Log.w(TAG, "Direct battery-opt-out intent unavailable; opening settings list", e)
            openBatteryOptimizationSettings()
        } catch (e: SecurityException) {
            // The direct intent is refused (SecurityException) when the
            // manifest permission is missing or the device blocks it —
            // the v0.1.1 device gate hit exactly this as a dead tap. Fall
            // back to the settings list either way, never a dead tap.
            Log.w(TAG, "Direct battery-opt-out intent refused; opening settings list", e)
            openBatteryOptimizationSettings()
        }
    }

    /** Opens the battery-optimisation settings list. Never throws. */
    private fun openBatteryOptimizationSettings() {
        try {
            startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
        } catch (e: ActivityNotFoundException) {
            Log.w(TAG, "Battery-optimisation settings unavailable", e)
        }
    }

    fun isAccessibilityServiceEnabled(): Boolean {
        val enabled = Settings.Secure.getString(
            contentResolver,
            Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES,
        ) ?: return false
        val serviceId = ComponentName(this, IsleAccessibilityService::class.java)
            .flattenToString()
        return enabled.split(":").any { it == serviceId }
    }

    fun isBatteryOptimisationIgnored(): Boolean {
        val power = getSystemService(Context.POWER_SERVICE) as PowerManager
        return power.isIgnoringBatteryOptimizations(packageName)
    }

    /** Reads the debug diagnostics. Never throws: every value has a fallback. */
    internal fun readDiagnostics(): Diagnostics {
        val insets = window.decorView.rootWindowInsets
        val cutout = insets?.displayCutout?.boundingRects
            ?.joinToString { "[${it.left},${it.top} - ${it.right},${it.bottom}]" }
            ?: "none"
        val statusBarHeight = insets?.getInsets(WindowInsets.Type.statusBars())?.top
            ?.toString() ?: "unknown"
        val snapshot = IsleStateHolder.lastSnapshot
        return Diagnostics(
            coreVersion = coreVersion(),
            cutoutRect = cutout,
            statusBarHeightPx = statusBarHeight,
            islandState = snapshot?.state?.name ?: "not shown yet",
            pillRect = snapshot?.let {
                "[${it.pillLeftPx},${it.pillTopPx} - ${it.pillRightPx},${it.pillBottomPx}]"
            } ?: "none",
            overlayVisible = IsleStateHolder.overlayVisible,
            canDrawOverlays = Settings.canDrawOverlays(this),
            notificationAccess = NotificationManagerCompat
                .getEnabledListenerPackages(this).isNotEmpty(),
            accessibilityEnabled = isAccessibilityServiceEnabled(),
            batteryOptimisationIgnored = isBatteryOptimisationIgnored(),
        )
    }

    private fun coreVersion(): String = try {
        isleCoreVersion()
    } catch (e: Throwable) {
        Log.w(TAG, "Core version unavailable", e)
        "unavailable"
    }
}

internal data class Diagnostics(
    val coreVersion: String,
    val cutoutRect: String,
    val statusBarHeightPx: String,
    val islandState: String,
    val pillRect: String,
    val overlayVisible: Boolean,
    val canDrawOverlays: Boolean,
    val notificationAccess: Boolean,
    val accessibilityEnabled: Boolean,
    val batteryOptimisationIgnored: Boolean,
)

private enum class StepState(val label: String) {
    GRANTED("Granted"),
    NOT_GRANTED("Not granted"),
    OPTIONAL("Optional for now"),
}

private data class OnboardingStep(
    val title: String,
    val reason: String,
    val state: StepState,
    val buttonText: String,
    val onOpenSettings: () -> Unit,
)

@Composable
private fun OnboardingScreen(activity: MainActivity, refreshTick: Int) {
    // refreshTick is read so the screen recomposes after a Settings trip.
    @Suppress("UNUSED_VARIABLE")
    val tick = refreshTick
    val context = LocalContext.current
    val steps = listOf(
        OnboardingStep(
            title = "1. Display over other apps",
            reason = "The island is a small black pill drawn over other apps, " +
                "including your home screen. Without this, it cannot appear at all.",
            state = if (Settings.canDrawOverlays(context)) StepState.GRANTED else StepState.NOT_GRANTED,
            buttonText = "Open display settings",
            onOpenSettings = activity::openOverlaySettings,
        ),
        OnboardingStep(
            title = "2. Notification access",
            reason = "The island shows what's playing and lets you pause, " +
                "skip, and seek from the pill. Android only shares the " +
                "now-playing feed with a notification listener, so music " +
                "needs this grant. Later, the island will also show a short " +
                "preview when a message arrives. If you skip this step, " +
                "music stays off and the island just shows the idle pill — " +
                "nothing nags you about it.",
            state = if (NotificationManagerCompat.getEnabledListenerPackages(context).isNotEmpty()) {
                StepState.GRANTED
            } else {
                StepState.OPTIONAL
            },
            buttonText = "Open notification settings",
            onOpenSettings = activity::openNotificationSettings,
        ),
        OnboardingStep(
            title = "3. Accessibility",
            reason = "The island is drawn by the accessibility service, which is " +
                "the only way an app can draw over the status bar and lock " +
                "screen. It never reads what is on your screen — it only draws " +
                "the pill and feels for taps on it.",
            state = if (activity.isAccessibilityServiceEnabled()) {
                StepState.GRANTED
            } else {
                StepState.NOT_GRANTED
            },
            buttonText = "Open accessibility settings",
            onOpenSettings = activity::openAccessibilitySettings,
        ),
        OnboardingStep(
            title = "4. Ignore battery optimisation",
            reason = "Some phones stop background apps to save battery. Letting " +
                "Otto Isle run unrestricted keeps the island alive after a restart.",
            state = if (activity.isBatteryOptimisationIgnored()) {
                StepState.GRANTED
            } else {
                StepState.NOT_GRANTED
            },
            buttonText = "Open battery settings",
            onOpenSettings = activity::openBatterySettings,
        ),
    )
    // Surface supplies LocalContentColor = White: without it the default
    // content colour is black, so every unstyled Text on this screen
    // rendered black on the black background in v0.1.0. Pure black
    // background keeps the OLED design; only the content colour changes.
    Surface(
        modifier = Modifier.fillMaxSize(),
        color = Color.Black,
        contentColor = Color.White,
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(24.dp),
            verticalArrangement = Arrangement.Top,
        ) {
            Text(
                text = "Otto Isle",
                style = MaterialTheme.typography.headlineLarge,
            )
            Spacer(modifier = Modifier.height(8.dp))
            Text(
                text = "The island lives over your camera cutout. A few permissions " +
                    "first — each one is explained below before you grant it.",
                style = MaterialTheme.typography.bodyLarge,
            )
            // Release-visible failure line (fix d): IsleOverlayController
            // records a one-line plain-language message in
            // IsleStateHolder.lastFailure when the native core call or the
            // overlay add fails, and clears it (null) on a successful
            // show(). Shown here, under the intro and above the steps —
            // NOT in the debug-only DiagnosticsSection — so a failure is
            // visible in release builds too. The @Volatile field is
            // re-read on every recomposition; the refreshTick bump in
            // onResume guarantees a fresh read whenever the user returns
            // from a Settings screen.
            val lastFailure = IsleStateHolder.lastFailure
            if (lastFailure != null) {
                Spacer(modifier = Modifier.height(16.dp))
                Text(
                    text = lastFailure,
                    style = MaterialTheme.typography.bodyMedium,
                    color = Color(0xFFFFB74D),
                )
            }
            Spacer(modifier = Modifier.height(24.dp))
            for (step in steps) {
                Text(text = step.title, style = MaterialTheme.typography.titleMedium)
                Spacer(modifier = Modifier.height(4.dp))
                Text(text = step.reason, style = MaterialTheme.typography.bodyMedium)
                Spacer(modifier = Modifier.height(4.dp))
                Text(
                    text = "Status: ${step.state.label}",
                    style = MaterialTheme.typography.bodyMedium,
                    color = Color.Gray,
                )
                Spacer(modifier = Modifier.height(8.dp))
                Button(
                    onClick = step.onOpenSettings,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(text = step.buttonText)
                }
                Spacer(modifier = Modifier.height(24.dp))
            }
            if (BuildConfig.DEBUG) {
                Divider()
                Spacer(modifier = Modifier.height(16.dp))
                DiagnosticsSection(activity.readDiagnostics())
            }
        }
    }
}

@Composable
private fun DiagnosticsSection(d: Diagnostics) {
    Text(
        text = "Diagnostics (debug build only)",
        style = MaterialTheme.typography.titleMedium,
    )
    Spacer(modifier = Modifier.height(8.dp))
    // Music is read live here, not through Diagnostics: it changes with
    // every track, and the onboarding screen is the place the island's
    // "music is off" state is visible in plain language.
    val music = IsleMusicState.current
    val musicText = music?.let {
        "${it.track} — ${if (it.playing) "playing" else "paused"}" +
            if (it.hasAlbumArt) " (art)" else " (no art)"
    } ?: "none"
    val rows = listOf(
        "Core version" to d.coreVersion,
        "Cutout" to d.cutoutRect,
        "Status-bar height" to "${d.statusBarHeightPx} px",
        "Island state" to d.islandState,
        "Pill" to d.pillRect,
        "Overlay visible" to d.overlayVisible.toString(),
        "Display over apps" to d.canDrawOverlays.toString(),
        "Notification access" to d.notificationAccess.toString(),
        "Accessibility" to d.accessibilityEnabled.toString(),
        "Battery optimisation ignored" to d.batteryOptimisationIgnored.toString(),
        "Music" to musicText,
    )
    for ((label, value) in rows) {
        Text(
            text = "$label: $value",
            style = MaterialTheme.typography.bodyMedium,
        )
        Spacer(modifier = Modifier.height(4.dp))
    }
}
