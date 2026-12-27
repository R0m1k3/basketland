package app.basketland.ui.common

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.tv.material3.Border
import androidx.tv.material3.Card
import androidx.tv.material3.CardDefaults
import androidx.tv.material3.Icon
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.data.MatchDto
import app.basketland.data.Team
import app.basketland.ui.theme.Icons
import app.basketland.ui.theme.Palette
import app.basketland.ui.theme.tabular
import app.basketland.ui.theme.isNba
import app.basketland.ui.theme.teamStyle
import coil.compose.AsyncImage

/** Logo rangé dans l'appli : version pour fond sombre (le « Jazz » violet du site s'y perdait). */
fun localLogo(abbr: String): String = "file:///android_asset/logos/${abbr.lowercase()}.webp"

/** Logo d'une équipe : celui de l'appli pour la NBA, sinon celui que donne le serveur. */
@Composable
fun TeamLogo(t: Team, size: Dp, absolute: (String) -> String) =
    if (isNba(t.abbr)) TeamLogo(localLogo(t.abbr), size) { it } else TeamLogo(t.logo, size, absolute)

/** Logo (chemin du serveur ou URL), carré. */
@Composable
fun TeamLogo(url: String?, size: Dp = 40.dp, absolute: (String) -> String) {
    if (url.isNullOrEmpty()) Spacer(Modifier.size(size))
    else AsyncImage(model = absolute(url), contentDescription = null, modifier = Modifier.size(size))
}

private val LINE = 52.dp
private val SCORE = 68.dp

@Composable
private fun TeamLine(t: Team, other: Team, absolute: (String) -> String) {
    Row(Modifier.height(LINE).padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        TeamLogo(t, 38.dp, absolute)
        Spacer(Modifier.width(10.dp))
        Text(
            teamStyle(t).nick.uppercase(),
            style = MaterialTheme.typography.titleLarge,
            color = scoreColor(t, other),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun ScoreCell(t: Team, other: Team) {
    Box(Modifier.width(SCORE).height(LINE).background(slabColor(t, other)), contentAlignment = Alignment.Center) {
        Text(t.score.toString(), style = MaterialTheme.typography.headlineMedium.tabular(), color = scoreColor(t, other), maxLines = 1)
    }
}

/** Petite étiquette (« VF », « VF 40 % »). */
@Composable
fun Tag(text: String, color: Color = Palette.dim, container: Color = Palette.ink600) {
    Text(
        text,
        style = MaterialTheme.typography.labelMedium,
        color = color,
        maxLines = 1,
        modifier = Modifier.background(container, RoundedCornerShape(4.dp)).padding(horizontal = 6.dp, vertical = 2.dp),
    )
}

/** Fond, bordure et agrandissement au focus, communs à toutes les cartes. */
@Composable
fun FocusCard(onClick: () -> Unit, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Card(
        onClick = onClick,
        modifier = modifier,
        shape = CardDefaults.shape(shape),
        scale = CardDefaults.scale(focusedScale = 1.04f),
        colors = CardDefaults.colors(
            containerColor = Palette.surface,
            contentColor = Palette.text,
            focusedContainerColor = Palette.ink700,
            focusedContentColor = Palette.text,
            pressedContainerColor = Palette.ink700,
            pressedContentColor = Palette.text,
        ),
        border = CardDefaults.border(
            border = Border(BorderStroke(1.dp, Palette.ink700), shape = shape),
            focusedBorder = Border(BorderStroke(3.dp, Palette.flame), shape = shape),
        ),
    ) { content() }
}

/** Ligne du bas d'une carte : la date ([dated]) ou l'état du match. */
private fun footer(m: MatchDto, dated: Boolean): String = when {
    dated && m.status == "final" -> shortDay(m.dayParis)
    m.status == "scheduled" -> "À venir"
    m.hasReplay && m.status == "final" -> "Replay"
    else -> statusLine(m)
}

/**
 * Carte de match : logos et noms à gauche, scores sur la couleur de chaque équipe à droite (l'heure
 * avant le match). [dated] : la date en bas, dans une rangée qui mélange les jours.
 */
@Composable
fun MatchCard(m: MatchDto, absolute: (String) -> String, modifier: Modifier = Modifier, dated: Boolean = false, onClick: () -> Unit) {
    val played = m.away.score != null && m.home.score != null
    FocusCard(onClick, modifier.width(CARD_WIDTH).testTag("carte-match")) {
        Column {
            Row {
                Column(Modifier.weight(1f)) {
                    TeamLine(m.away, m.home, absolute)
                    TeamLine(m.home, m.away, absolute)
                }
                if (played) {
                    Column {
                        ScoreCell(m.away, m.home)
                        ScoreCell(m.home, m.away)
                    }
                } else {
                    Box(Modifier.height(LINE * 2).padding(start = 8.dp, end = 14.dp), contentAlignment = Alignment.Center) {
                        Text(m.timeParis, style = MaterialTheme.typography.headlineMedium.tabular(), color = Palette.text, maxLines = 1)
                    }
                }
            }
            Row(
                Modifier.fillMaxWidth().height(40.dp).background(Palette.ink900).padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                if (m.hasReplay) Icon(Icons.Play, "Replay disponible", Modifier.size(22.dp), tint = Palette.flame)
                Text(
                    footer(m, dated),
                    style = MaterialTheme.typography.labelLarge,
                    color = if (m.status == "live") Palette.live else if (m.hasReplay) Palette.text else Palette.dim,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                badges(m).filter { it != REPLAY }.forEach { Tag(it) }
            }
        }
    }
}
