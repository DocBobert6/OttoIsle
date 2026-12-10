package app.otto.isle

import androidx.compose.material3.Typography
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight

/**
 * The app's default typefaces (PLAN §3).
 *
 * Satoshi is the embedded default — Regular for body/labels, Medium for
 * headings — staged at build time as generated font resources (see
 * downloadSatoshiFonts in app/build.gradle.kts). It is NEVER a named,
 * selectable option: there is no font setting in v1, and the name never
 * appears in user-visible UI. The one quiet credit line lives in the
 * README only.
 */
object IsleTypography {

    val regular: FontFamily = FontFamily(Font(R.font.satoshi_regular, FontWeight.Normal))

    val medium: FontFamily = FontFamily(Font(R.font.satoshi_medium, FontWeight.Medium))

    /** The default face for all text. */
    val default: FontFamily get() = regular

    fun materialTypography(): Typography {
        val base = Typography()
        return base.copy(
            displayLarge = base.displayLarge.copy(fontFamily = medium),
            displayMedium = base.displayMedium.copy(fontFamily = medium),
            displaySmall = base.displaySmall.copy(fontFamily = medium),
            headlineLarge = base.headlineLarge.copy(fontFamily = medium),
            headlineMedium = base.headlineMedium.copy(fontFamily = medium),
            headlineSmall = base.headlineSmall.copy(fontFamily = medium),
            titleLarge = base.titleLarge.copy(fontFamily = medium),
            titleMedium = base.titleMedium.copy(fontFamily = medium),
            titleSmall = base.titleSmall.copy(fontFamily = medium),
            bodyLarge = base.bodyLarge.copy(fontFamily = regular),
            bodyMedium = base.bodyMedium.copy(fontFamily = regular),
            bodySmall = base.bodySmall.copy(fontFamily = regular),
            labelLarge = base.labelLarge.copy(fontFamily = regular),
            labelMedium = base.labelMedium.copy(fontFamily = regular),
            labelSmall = base.labelSmall.copy(fontFamily = regular),
        )
    }
}
