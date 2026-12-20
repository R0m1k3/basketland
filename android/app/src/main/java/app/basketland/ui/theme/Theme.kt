package app.basketland.ui.theme

import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.darkColorScheme

/** Couleurs de l'appli : fond sombre du site, accent orange basket (`flame`). */
object Palette {
    val bg = Color(0xFF0B0B0E)
    val surface = Color(0xFF17171C)
    val flame = Color(0xFFFF5A1F)
    val text = Color(0xFFF2F2F5)
    val muted = Color(0xFF9A9AA6)
}

@Composable
fun BasketlandTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Palette.flame,
            onPrimary = Color.White,
            background = Palette.bg,
            onBackground = Palette.text,
            surface = Palette.surface,
            onSurface = Palette.text,
            onSurfaceVariant = Palette.muted,
            border = Palette.flame,
        ),
        content = content,
    )
}
