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
 * There is no NotificationListenerService in this build (that is Build 4):
 * the notification-access step explains that plainly and is optional for
 * now. There are no Settings toggles beyond these permission steps, no
 * live activity, no expanded view.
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

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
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
                OnboardingScreen(activity = this, refreshTick = refreshTick)
            }
        }
    }

    override fun onResume() {
        super.onResume()
        refreshTick++
        // If the overlay is up but the foreground service was refused
        // earlier (Android 15), retry now that the app is user-visible.
        if (IsleStateHolder.overlayVisible && !IsleForegroundService.isRunning) {
            IsleForegroundService.start(this)
        }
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
            startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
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
            reason = "Later, the island will show a short preview when a message " +
                "arrives. This first version does not read notifications yet, " +
                "so you can skip this step for now.",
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
    )
    for ((label, value) in rows) {
        Text(
            text = "$label: $value",
            style = MaterialTheme.typography.bodyMedium,
        )
        Spacer(modifier = Modifier.height(4.dp))
    }
}
