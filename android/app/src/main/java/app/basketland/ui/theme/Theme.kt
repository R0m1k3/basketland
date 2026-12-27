package app.basketland.ui.theme

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import androidx.tv.material3.LocalContentColor
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Typography
import androidx.tv.material3.darkColorScheme
import app.basketland.R

/** « Night Court », la palette du site (`tailwind.config.ts`) : encre, papier chaud, un seul accent. */
object Palette {
    val bg = Color(0xFF0B0B0E)
    val ink900 = Color(0xFF111116)
    val surface = Color(0xFF16161C)
    val ink800 = Color(0xFF1C1C24)
    val ink700 = Color(0xFF26262F)
    val ink600 = Color(0xFF34343F)
    val text = Color(0xFFF2EFE9)
    val dim = Color(0xFFC9C6BF)
    val muted = Color(0xFF9A98A3)
    val flame = Color(0xFFFF5A1F)
    val live = Color(0xFFFF3B4E)
}

/** Titres, noms d'équipe, scores. */
val Display = FontFamily(
    Font(R.font.barlow_condensed_semibold, FontWeight.SemiBold),
    Font(R.font.barlow_condensed_bold, FontWeight.Bold),
)
val Sans = FontFamily(
    Font(R.font.inter_regular, FontWeight.Normal),
    Font(R.font.inter_medium, FontWeight.Medium),
    Font(R.font.inter_semibold, FontWeight.SemiBold),
)

private fun display(size: Int, line: Int = size + 4) =
    TextStyle(fontFamily = Display, fontWeight = FontWeight.SemiBold, fontSize = size.sp, lineHeight = line.sp)

private fun sans(size: Int, weight: FontWeight = FontWeight.Normal) =
    TextStyle(fontFamily = Sans, fontWeight = weight, fontSize = size.sp, lineHeight = (size * 1.4f).sp)

/** Chiffres de même largeur (scores, temps, colonnes de statistiques). */
fun TextStyle.tabular() = copy(fontFeatureSettings = "tnum")

private val Type = Typography(
    displayLarge = display(100, 100),
    displayMedium = display(72, 74),
    displaySmall = display(40),
    headlineLarge = display(34),
    headlineMedium = display(28),
    headlineSmall = display(24),
    titleLarge = display(22),
    titleMedium = display(20),
    titleSmall = sans(17, FontWeight.SemiBold),
    bodyLarge = sans(16),
    bodyMedium = sans(14),
    bodySmall = sans(13),
    labelLarge = sans(15, FontWeight.Medium),
    labelMedium = sans(14, FontWeight.Medium),
    labelSmall = sans(12, FontWeight.Medium),
)

@Composable
fun BasketlandTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Palette.flame,
            // Encre et non blanc sur la flamme : 6,9:1 au lieu de 3:1.
            onPrimary = Palette.bg,
            background = Palette.bg,
            onBackground = Palette.text,
            surface = Palette.surface,
            onSurface = Palette.text,
            surfaceVariant = Palette.ink800,
            onSurfaceVariant = Palette.muted,
            secondaryContainer = Palette.ink700,
            onSecondaryContainer = Palette.text,
            inverseSurface = Palette.text,
            inverseOnSurface = Palette.bg,
            border = Palette.ink600,
        ),
        typography = Type,
    ) {
        // Hors d'une `Surface`, `Text` prend cette couleur : NOIR par défaut, donc invisible ici.
        CompositionLocalProvider(LocalContentColor provides Palette.text, content = content)
    }
}
