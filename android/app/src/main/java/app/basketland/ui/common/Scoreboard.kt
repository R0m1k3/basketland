package app.basketland.ui.common

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.tv.material3.Icon
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.data.MatchDto
import app.basketland.data.Team
import app.basketland.ui.theme.Icons
import app.basketland.ui.theme.Palette
import app.basketland.ui.theme.tabular
import app.basketland.ui.theme.teamStyle

/** Match joué et perdu. */
fun lost(t: Team, other: Team): Boolean = t.score != null && other.score != null && t.score < other.score

/** Couleur du nom et du score : le perdant est un peu plus sourd, mais toujours lisible à 3 mètres. */
fun scoreColor(t: Team, other: Team): Color = if (lost(t, other)) Palette.dim else Palette.text

/**
 * Couleur de fond du score : celle de l'équipe, corrigée pour porter un texte clair (rouges et bleus
 * vifs assombris) et rester visible sur l'encre (noir des Spurs, bleu nuit des Pelicans éclaircis).
 * Celle du perdant est éteinte : le vainqueur se voit avant de lire.
 */
fun slabColor(t: Team, other: Team): Color {
    val c = teamStyle(t).primary
    val light = c.luminance()
    val base = when {
        light < 0.008f -> lerp(c, Color.White, 0.36f)
        light < 0.03f -> lerp(c, Color.White, 0.14f)
        else -> lerp(c, Color.Black, 0.1f)
    }
    return if (lost(t, other)) lerp(base, Palette.ink800, 0.62f) else base
}

private val SLAB = 180.dp
private val STRIPE = 40.dp
private val TIME = 210.dp

/** Bande penchée, de [left] à [right] à mi-hauteur. */
private fun DrawScope.slab(left: Float, right: Float, lean: Float, color: Color) {
    val p = Path().apply {
        moveTo(left + lean, 0f)
        lineTo(right + lean, 0f)
        lineTo(right - lean, size.height)
        lineTo(left - lean, size.height)
        close()
    }
    drawPath(p, color)
}

@Composable
private fun Side(t: Team, other: Team, logo: Dp, absolute: (String) -> String, modifier: Modifier) {
    val s = teamStyle(t)
    Column(modifier.padding(horizontal = 16.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        TeamLogo(t, logo, absolute)
        Spacer(Modifier.height(8.dp))
        if (s.city.isNotEmpty()) {
            Text(s.city, style = MaterialTheme.typography.bodyLarge, color = Palette.dim, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Text(
            s.nick.uppercase(),
            style = MaterialTheme.typography.headlineLarge,
            color = Palette.text,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            textAlign = TextAlign.Center,
        )
    }
}

/**
 * Tableau d'affichage d'un match : logos et noms sur l'encre, scores sur la couleur de chaque
 * équipe. Avant le match, l'heure prend la place des scores.
 */
@Composable
fun Scoreboard(m: MatchDto, absolute: (String) -> String, height: Dp, modifier: Modifier = Modifier, logo: Dp = 112.dp) {
    val played = m.away.score != null && m.home.score != null
    val away = slabColor(m.away, m.home)
    val home = slabColor(m.home, m.away)
    Box(modifier.fillMaxWidth().height(height).background(Palette.surface)) {
        Canvas(Modifier.fillMaxSize()) {
            val c = size.width / 2
            val lean = size.height * 0.09f
            val gap = 2.dp.toPx()
            if (played) {
                slab(c - SLAB.toPx(), c - gap, lean, away)
                slab(c + gap, c + SLAB.toPx(), lean, home)
            } else {
                val half = TIME.toPx() / 2
                slab(c - half - STRIPE.toPx(), c - half, lean, away)
                slab(c + half, c + half + STRIPE.toPx(), lean, home)
            }
        }
        Row(Modifier.fillMaxSize(), verticalAlignment = Alignment.CenterVertically) {
            Side(m.away, m.home, logo, absolute, Modifier.weight(1f))
            if (played) {
                val style = MaterialTheme.typography.displayLarge.tabular()
                Text(m.away.score.toString(), Modifier.width(SLAB), scoreColor(m.away, m.home), textAlign = TextAlign.Center, style = style, maxLines = 1)
                Text(m.home.score.toString(), Modifier.width(SLAB), scoreColor(m.home, m.away), textAlign = TextAlign.Center, style = style, maxLines = 1)
            } else {
                Text(
                    m.timeParis,
                    Modifier.width(TIME + STRIPE * 2),
                    Palette.text,
                    textAlign = TextAlign.Center,
                    style = MaterialTheme.typography.displayMedium.tabular(),
                    maxLines = 1,
                )
            }
            Side(m.home, m.away, logo, absolute, Modifier.weight(1f))
        }
    }
}

/** Sous le tableau : la date à gauche, ce qu'on peut regarder à droite. */
@Composable
fun MatchStrip(m: MatchDto, modifier: Modifier = Modifier, replay: Boolean = m.hasReplay) {
    Row(
        modifier.fillMaxWidth().height(44.dp).background(Palette.ink900).padding(horizontal = EDGE),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        val style = MaterialTheme.typography.titleSmall
        Text(frenchDay(m.dayParis), style = style, color = Palette.text, maxLines = 1)
        if (m.status == "live") {
            Canvas(Modifier.size(10.dp)) { drawCircle(Palette.live, center = Offset(size.width / 2, size.height / 2)) }
            Text(statusLine(m), style = style, color = Palette.text, maxLines = 1)
        }
        Spacer(Modifier.weight(1f))
        if (replay) {
            Icon(Icons.Play, null, Modifier.size(24.dp), tint = Palette.flame)
            Text("Replay disponible", style = style, color = Palette.text, maxLines = 1)
            badges(m).filter { it != REPLAY }.forEach { Tag(it) }
        } else if (m.status == "final") {
            Text("Pas encore de replay", style = style, color = Palette.dim, maxLines = 1)
        }
    }
}
