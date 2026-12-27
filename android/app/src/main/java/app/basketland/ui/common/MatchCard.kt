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
import androidx.compose.ui.graphics.Brush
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
import app.basketland.ui.theme.teamStyle
import coil.compose.AsyncImage

/** Logo d'équipe (chemin du serveur ou URL), carré. */
@Composable
fun TeamLogo(url: String?, size: Dp = 40.dp, absolute: (String) -> String) {
    if (url.isNullOrEmpty()) Spacer(Modifier.size(size))
    else AsyncImage(model = absolute(url), contentDescription = null, modifier = Modifier.size(size))
}

/** Perdant : estompé, comme sur le site. */
fun scoreColor(t: Team, other: Team): Color =
    if (t.score != null && other.score != null && t.score < other.score) Palette.muted else Palette.text

@Composable
private fun TeamLine(t: Team, other: Team, absolute: (String) -> String) {
    val color = scoreColor(t, other)
    Row(verticalAlignment = Alignment.CenterVertically) {
        TeamLogo(t.logo, 32.dp, absolute)
        Spacer(Modifier.width(10.dp))
        Text(
            teamStyle(t).nick.uppercase(),
            style = MaterialTheme.typography.titleMedium,
            color = color,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        t.score?.let { Text(it.toString(), style = MaterialTheme.typography.headlineSmall.tabular(), color = color) }
    }
}

/** Petite étiquette (« VF », « VF 40 % »). */
@Composable
fun Tag(text: String, color: Color = Palette.dim, container: Color = Palette.ink600) {
    Text(
        text,
        style = MaterialTheme.typography.labelSmall,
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

/** Carte de match : liseré aux couleurs des équipes, noms, scores, état, replay et VF. */
@Composable
fun MatchCard(m: MatchDto, absolute: (String) -> String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val away = teamStyle(m.away)
    val home = teamStyle(m.home)
    FocusCard(onClick, modifier.width(CARD_WIDTH).testTag("carte-match")) {
        Column {
            Box(Modifier.fillMaxWidth().height(3.dp).background(Brush.horizontalGradient(listOf(away.accent, home.accent))))
            Column(Modifier.padding(horizontal = 14.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                TeamLine(m.away, m.home, absolute)
                TeamLine(m.home, m.away, absolute)
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.padding(top = 4.dp).height(20.dp)) {
                    Text(
                        statusLine(m),
                        style = MaterialTheme.typography.labelMedium,
                        color = if (m.status == "live") Palette.live else Palette.muted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    badges(m).forEach { b ->
                        if (b == REPLAY) Icon(Icons.Play, "Replay disponible", Modifier.size(20.dp), tint = Palette.flame) else Tag(b)
                    }
                }
            }
        }
    }
}
