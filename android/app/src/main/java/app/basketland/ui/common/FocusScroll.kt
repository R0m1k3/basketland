@file:OptIn(ExperimentalFoundationApi::class)

package app.basketland.ui.common

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.gestures.BringIntoViewSpec
import androidx.compose.foundation.gestures.LocalBringIntoViewSpec
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.abs

/** Marge à gauche du contenu. Égale à l'écart entre cartes : la carte précédente sort en entier. */
val EDGE = 24.dp

/** Trois cartes entières par rangée (960 dp, moins le menu et les marges), la quatrième hors écran. */
val CARD_WIDTH = (784f / 3).dp

/**
 * L'élément sélectionné se cale à [lead] pixels du début. Le réglage TV d'origine le mettait à 30 %
 * de l'écran, et coupait donc la carte de gauche en deux.
 */
class AlignToStart(private val lead: Float) : BringIntoViewSpec {
    override fun calculateScrollDistance(offset: Float, size: Float, containerSize: Float): Float {
        val d = offset - lead
        return if (abs(d) < 1f) 0f else d
    }
}

/** Fait défiler la page [content] en gardant l'élément sélectionné à [lead] du haut. */
@Composable
fun AlignFocus(lead: Dp, content: @Composable () -> Unit) {
    val px = with(LocalDensity.current) { lead.toPx() }
    CompositionLocalProvider(LocalBringIntoViewSpec provides remember(px) { AlignToStart(px) }, content = content)
}

/** Marge de fin : en bout de rangée, la première carte visible reste entière elle aussi. */
fun endPadding(viewport: Dp, card: Dp, gap: Dp = EDGE): Dp {
    val fit = ((viewport - EDGE + gap) / (card + gap)).toInt().coerceAtLeast(1)
    return (viewport - EDGE - card * fit - gap * (fit - 1)).coerceAtLeast(EDGE)
}

/** Rangée de cartes de largeur [card] : jamais de carte coupée à gauche. */
@Composable
fun CardRow(card: Dp = CARD_WIDTH, content: LazyListScope.() -> Unit) {
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val end = endPadding(maxWidth, card)
        AlignFocus(EDGE) {
            LazyRow(
                horizontalArrangement = Arrangement.spacedBy(EDGE),
                // Marge verticale : place pour la carte agrandie par la sélection.
                contentPadding = PaddingValues(start = EDGE, end = end, top = 10.dp, bottom = 10.dp),
                content = content,
            )
        }
    }
}
