package app.otto.isle

import android.content.Context
import android.provider.Settings
import android.util.Log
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
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.app.NotificationManagerCompat
import app.otto.isle.core.IslePillGeometry
import app.otto.isle.core.isleSnapshotForCutout
import app.otto.isle.core.isleSnapshotForCutoutWithGeometry
import kotlin.math.roundToInt

private const val TAG = "IsleSettingsScreen"

/** Slider ranges in dp (PLAN Phase 2.5, Build 3). */
private val WIDTH_RANGE = 60f..240f
private val HEIGHT_RANGE = 16f..96f
private val OFFSET_X_RANGE = -120f..120f
private val OFFSET_Y_RANGE = -24f..24f

/** Fallback pill width in dp when no cutout has ever been measured. */
private const val FALLBACK_WIDTH_DP = 120f
/** Fallback pill height in dp when no cutout has ever been measured. */
private const val FALLBACK_HEIGHT_DP = 28f

/** The pill's effective size and position, in dp, as the core draws it. */
private data class EffectiveGeometry(
    val widthDp: Float,
    val heightDp: Float,
    val offsetXDp: Float,
    val offsetYDp: Float,
)

/**
 * The pill's effective size and position in dp, from the stored cutout
 * and the stored geometry, through the Rust core.
 *
 * Width and height come from the geometry-applied snapshot's rect; the
 * offsets come from that rect measured against the automatic snapshot's
 * rect (centre-to-centre horizontally, top-to-top vertically), so the
 * sliders show what the pill actually does, not just what is stored.
 * Anything unavailable — no stored cutout, a missing status-bar height,
 * a native failure — falls back to 120dp wide and the cutout-derived
 * height (cutout height + 4dp padding, the automatic pill's height),
 * with zero offsets.
 */
private fun computeEffectiveGeometry(context: Context): EffectiveGeometry {
    val stored = IsleCutoutStore.load(context)
    if (stored == null) {
        return EffectiveGeometry(FALLBACK_WIDTH_DP, FALLBACK_HEIGHT_DP, 0f, 0f)
    }
    val metrics = context.resources.displayMetrics
    val density = metrics.density
    val fallback = EffectiveGeometry(
        widthDp = FALLBACK_WIDTH_DP,
        heightDp = stored.rect.height() / density + 4f,
        offsetXDp = 0f,
        offsetYDp = 0f,
    )
    if (stored.statusBarHeightPx <= 0) return fallback
    val geometry = IsleSettingsStore.loadGeometry(context)
    return try {
        val automatic = isleSnapshotForCutout(
            cutoutLeft = stored.rect.left,
            cutoutTop = stored.rect.top,
            cutoutRight = stored.rect.right,
            cutoutBottom = stored.rect.bottom,
            statusBarHeightPx = stored.statusBarHeightPx,
            screenWidthPx = metrics.widthPixels,
            screenHeightPx = metrics.heightPixels,
            density = density,
        )
        val effective = isleSnapshotForCutoutWithGeometry(
            cutoutLeft = stored.rect.left,
            cutoutTop = stored.rect.top,
            cutoutRight = stored.rect.right,
            cutoutBottom = stored.rect.bottom,
            statusBarHeightPx = stored.statusBarHeightPx,
            screenWidthPx = metrics.widthPixels,
            screenHeightPx = metrics.heightPixels,
            density = density,
            geometry = geometry,
        )
        val autoCentreX = (automatic.pillLeftPx + automatic.pillRightPx) / 2f
        val effCentreX = (effective.pillLeftPx + effective.pillRightPx) / 2f
        EffectiveGeometry(
            widthDp = ((effective.pillRightPx - effective.pillLeftPx) / density)
                .coerceIn(WIDTH_RANGE),
            heightDp = ((effective.pillBottomPx - effective.pillTopPx) / density)
                .coerceIn(HEIGHT_RANGE),
            offsetXDp = ((effCentreX - autoCentreX) / density)
                .coerceIn(OFFSET_X_RANGE),
            offsetYDp = ((effective.pillTopPx - automatic.pillTopPx) / density)
                .coerceIn(OFFSET_Y_RANGE),
        )
    } catch (e: Throwable) {
        Log.w(TAG, "Effective geometry unavailable; using the automatic values", e)
        fallback
    }
}

/**
 * The Settings screen (Build 3), shown by [MainActivity] once setup is
 * complete. Pure black, Satoshi typography from the activity's theme.
 *
 * Two sections, nothing else:
 * - Pill size & position: four 1dp-step sliders (width, height,
 *   horizontal offset, vertical offset). Moving any slider writes a FULL
 *   explicit geometry — all four values — to [IsleSettingsStore], and the
 *   overlay applies it live. "Reset to cutout" clears the stored geometry
 *   and returns the sliders to the automatic values. The sliders move and
 *   resize the pill only: it stays pure black, no colour or glow. While
 *   this screen is in the foreground the island carries a thin light
 *   preview outline (v0.3.1) so the black pill is visible against this
 *   screen's black background; the outline disappears the moment this
 *   screen leaves the foreground — it is never part of the island
 *   itself.
 * - Permissions: the four grants as read-only status rows, each with a
 *   button to the matching Settings screen while not granted. A grant
 *   revoked later shows here as Not granted — the onboarding never
 *   re-runs.
 *
 * Deliberately absent: the notification allowlist editor (Build 5),
 * feature toggles for unbuilt features, any colour/theme picker.
 */
@Composable
fun IsleSettingsScreen(activity: MainActivity, refreshTick: Int) {
    // refreshTick is read so the screen recomposes after a Settings trip.
    @Suppress("UNUSED_VARIABLE")
    val tick = refreshTick
    val context = LocalContext.current
    val initial = remember { computeEffectiveGeometry(context) }
    var widthDp by remember { mutableFloatStateOf(initial.widthDp) }
    var heightDp by remember { mutableFloatStateOf(initial.heightDp) }
    var offsetXDp by remember { mutableFloatStateOf(initial.offsetXDp) }
    var offsetYDp by remember { mutableFloatStateOf(initial.offsetYDp) }

    // Writes one FULL explicit geometry: once the user touches any
    // slider, all four values become explicit. The four values are
    // passed in explicitly — the changed slider's NEW value from its
    // onValueChange, the other three from state — so the saved geometry
    // never depends on reading a just-assigned Compose state value back
    // (v0.3.1 live-path hardening).
    fun persistGeometry(
        width: Float,
        height: Float,
        offsetX: Float,
        offsetY: Float,
    ) {
        IsleSettingsStore.saveGeometry(
            context,
            IslePillGeometry(
                widthDp = width.roundToInt().toFloat(),
                heightDp = height.roundToInt().toFloat(),
                offsetXDp = offsetX.roundToInt().toFloat(),
                offsetYDp = offsetY.roundToInt().toFloat(),
            ),
        )
    }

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
                text = "Settings",
                style = MaterialTheme.typography.titleLarge,
            )
            Spacer(modifier = Modifier.height(24.dp))
            Text(
                text = "Pill size & position",
                style = MaterialTheme.typography.titleMedium,
            )
            Spacer(modifier = Modifier.height(4.dp))
            Text(
                text = "Drag a slider and the pill moves at once. " +
                    "Reset returns it to the camera cutout.",
                style = MaterialTheme.typography.bodyMedium,
            )
            Spacer(modifier = Modifier.height(16.dp))
            PillGeometrySlider(
                label = "Width",
                valueDp = widthDp,
                range = WIDTH_RANGE,
                // 180 one-dp intervals between 60 and 240.
                steps = 179,
                onValueChange = { v ->
                    val newWidth = v.roundToInt().toFloat()
                    widthDp = newWidth
                    persistGeometry(newWidth, heightDp, offsetXDp, offsetYDp)
                },
            )
            PillGeometrySlider(
                label = "Height",
                valueDp = heightDp,
                range = HEIGHT_RANGE,
                // 80 one-dp intervals between 16 and 96.
                steps = 79,
                onValueChange = { v ->
                    val newHeight = v.roundToInt().toFloat()
                    heightDp = newHeight
                    persistGeometry(widthDp, newHeight, offsetXDp, offsetYDp)
                },
            )
            PillGeometrySlider(
                label = "Horizontal offset",
                valueDp = offsetXDp,
                range = OFFSET_X_RANGE,
                // 240 one-dp intervals between -120 and 120.
                steps = 239,
                onValueChange = { v ->
                    val newOffsetX = v.roundToInt().toFloat()
                    offsetXDp = newOffsetX
                    persistGeometry(widthDp, heightDp, newOffsetX, offsetYDp)
                },
            )
            PillGeometrySlider(
                label = "Vertical offset",
                valueDp = offsetYDp,
                range = OFFSET_Y_RANGE,
                // 48 one-dp intervals between -24 and 24.
                steps = 47,
                onValueChange = { v ->
                    val newOffsetY = v.roundToInt().toFloat()
                    offsetYDp = newOffsetY
                    persistGeometry(widthDp, heightDp, offsetXDp, newOffsetY)
                },
            )
            Spacer(modifier = Modifier.height(8.dp))
            Button(
                onClick = {
                    IsleSettingsStore.clearGeometry(context)
                    // apply() lands in memory at once, so the recompute
                    // below already sees the cleared (automatic) geometry.
                    val reset = computeEffectiveGeometry(context)
                    widthDp = reset.widthDp
                    heightDp = reset.heightDp
                    offsetXDp = reset.offsetXDp
                    offsetYDp = reset.offsetYDp
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(text = "Reset to cutout")
            }
            Spacer(modifier = Modifier.height(24.dp))
            Divider()
            Spacer(modifier = Modifier.height(16.dp))
            Text(
                text = "Permissions",
                style = MaterialTheme.typography.titleMedium,
            )
            Spacer(modifier = Modifier.height(4.dp))
            Text(
                text = "If a permission is ever switched off, it shows here as " +
                    "Not granted — the setup screens do not come back.",
                style = MaterialTheme.typography.bodyMedium,
            )
            Spacer(modifier = Modifier.height(16.dp))
            PermissionRow(
                title = "Display over other apps",
                granted = Settings.canDrawOverlays(context),
                buttonText = "Open display settings",
                onOpenSettings = activity::openOverlaySettings,
            )
            PermissionRow(
                title = "Notification access",
                granted = NotificationManagerCompat
                    .getEnabledListenerPackages(context).isNotEmpty(),
                buttonText = "Open notification settings",
                onOpenSettings = activity::openNotificationSettings,
            )
            PermissionRow(
                title = "Accessibility",
                granted = activity.isAccessibilityServiceEnabled(),
                buttonText = "Open accessibility settings",
                onOpenSettings = activity::openAccessibilitySettings,
            )
            PermissionRow(
                title = "Ignore battery optimisation",
                granted = activity.isBatteryOptimisationIgnored(),
                buttonText = "Open battery settings",
                onOpenSettings = activity::openBatterySettings,
            )
        }
    }
}

/** One labelled slider with its current value in dp. Step is 1dp. */
@Composable
private fun PillGeometrySlider(
    label: String,
    valueDp: Float,
    range: ClosedFloatingPointRange<Float>,
    steps: Int,
    onValueChange: (Float) -> Unit,
) {
    Text(
        text = "$label — ${valueDp.roundToInt()} dp",
        style = MaterialTheme.typography.bodyMedium,
    )
    Slider(
        value = valueDp,
        onValueChange = onValueChange,
        valueRange = range,
        steps = steps,
        modifier = Modifier.fillMaxWidth(),
    )
    Spacer(modifier = Modifier.height(8.dp))
}

/** One permission status row, with a Settings button while not granted. */
@Composable
private fun PermissionRow(
    title: String,
    granted: Boolean,
    buttonText: String,
    onOpenSettings: () -> Unit,
) {
    Text(text = title, style = MaterialTheme.typography.titleMedium)
    Spacer(modifier = Modifier.height(4.dp))
    Text(
        text = "Status: ${if (granted) "Granted" else "Not granted"}",
        style = MaterialTheme.typography.bodyMedium,
        color = Color.Gray,
    )
    if (!granted) {
        Spacer(modifier = Modifier.height(8.dp))
        Button(
            onClick = onOpenSettings,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(text = buttonText)
        }
    }
    Spacer(modifier = Modifier.height(24.dp))
}
