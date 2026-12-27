package app.basketland.ui.common

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.dp
import androidx.tv.material3.Border
import androidx.tv.material3.Button
import androidx.tv.material3.ButtonDefaults
import androidx.tv.material3.Icon
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.ui.theme.Palette

/**
 * Bouton de l'appli. Sélectionné à la télécommande : flamme pleine, texte encre. Choix en cours
 * ([selected]) : contour flamme. Les deux états se distinguent toujours.
 */
@Composable
fun PillButton(
    text: String?,
    icon: ImageVector? = null,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    selected: Boolean = false,
    compact: Boolean = false,
    description: String? = null,
) {
    val round = text == null
    val line = if (selected) Border(BorderStroke(2.dp, Palette.flame), shape = CircleShape) else Border.None
    Button(
        onClick = onClick,
        modifier = modifier,
        enabled = enabled,
        shape = ButtonDefaults.shape(CircleShape),
        scale = ButtonDefaults.scale(focusedScale = 1.05f),
        colors = ButtonDefaults.colors(
            containerColor = Palette.ink700,
            contentColor = Palette.text,
            focusedContainerColor = Palette.flame,
            focusedContentColor = Palette.bg,
            pressedContainerColor = Palette.flame,
            pressedContentColor = Palette.bg,
            disabledContainerColor = Color.Transparent,
            disabledContentColor = Palette.muted,
        ),
        border = ButtonDefaults.border(border = line, focusedBorder = Border.None, pressedBorder = Border.None),
        contentPadding = when {
            round -> PaddingValues(12.dp)
            compact -> PaddingValues(horizontal = 14.dp, vertical = 7.dp)
            else -> PaddingValues(horizontal = 18.dp, vertical = 10.dp)
        },
    ) {
        if (icon != null) Icon(icon, description, Modifier.size(20.dp))
        if (icon != null && text != null) Spacer(Modifier.width(8.dp))
        if (text != null) Text(text, style = if (compact) MaterialTheme.typography.labelMedium else MaterialTheme.typography.labelLarge, maxLines = 1)
    }
}
