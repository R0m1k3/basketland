package app.basketland.ui.common

import androidx.compose.animation.core.withInfiniteAnimationFrameMillis
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.basketland.ui.theme.Palette

private const val TURN_MS = 900L

/** Position (degrés) du rond après [ms] : un tour en 0,9 s. */
fun spinnerAngle(ms: Long): Float = (ms % TURN_MS) * 360f / TURN_MS

/**
 * Rond de chargement. Il suit l'horloge de l'écran, pas les animations du système : celles-ci
 * peuvent être coupées (échelle à 0 dans les options pour les développeurs), et tout rond qui en dépend reste figé.
 */
@Composable
fun Spinner(modifier: Modifier = Modifier, size: Dp = 56.dp) {
    var angle by remember { mutableFloatStateOf(0f) }
    LaunchedEffect(Unit) {
        while (true) withInfiniteAnimationFrameMillis { angle = spinnerAngle(it) }
    }
    Canvas(modifier.size(size)) {
        val w = this.size.width * 0.1f
        val box = Size(this.size.width - w, this.size.height - w)
        drawCircle(Color.Black.copy(alpha = 0.45f), radius = this.size.width / 2 + w)
        drawArc(Color.White.copy(alpha = 0.25f), 0f, 360f, false, Offset(w / 2, w / 2), box, style = Stroke(w))
        drawArc(Palette.flame, angle - 90f, 100f, false, Offset(w / 2, w / 2), box, style = Stroke(w, cap = StrokeCap.Round))
    }
}
