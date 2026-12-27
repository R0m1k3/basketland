package app.basketland.ui.home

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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.tv.material3.Icon
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.data.MatchDto
import app.basketland.data.Team
import app.basketland.ui.common.FocusCard
import app.basketland.ui.common.REPLAY
import app.basketland.ui.common.Tag
import app.basketland.ui.common.TeamLogo
import app.basketland.ui.common.badges
import app.basketland.ui.common.frenchDay
import app.basketland.ui.common.scoreColor
import app.basketland.ui.theme.Icons
import app.basketland.ui.theme.Palette
import app.basketland.ui.theme.tabular
import app.basketland.ui.theme.teamStyle

/** Dégradé aux couleurs des deux équipes, sombre au centre : le score y reste lisible. */
fun teamsBrush(away: Team, home: Team): Brush {
    // Un peu assombries : le texte clair reste lisible sur un rouge ou un bleu vif.
    val a = lerp(teamStyle(away).primary, Palette.bg, 0.25f)
    val h = lerp(teamStyle(home).primary, Palette.bg, 0.25f)
    return Brush.horizontalGradient(
        0f to a, 0.28f to a.copy(alpha = 0.55f), 0.46f to Palette.surface, 0.54f to Palette.surface, 0.72f to h.copy(alpha = 0.55f), 1f to h,
    )
}

/** Une équipe en grand : logo, ville, nom. */
@Composable
fun TeamBlock(t: Team, other: Team, absolute: (String) -> String, modifier: Modifier = Modifier) {
    val s = teamStyle(t)
    Column(modifier, horizontalAlignment = Alignment.CenterHorizontally) {
        TeamLogo(t.logo?.replace("/96/", "/256/"), 92.dp, absolute)
        Text(s.city, style = MaterialTheme.typography.labelMedium, color = Palette.text, maxLines = 1)
        Text(
            s.nick.uppercase(),
            style = MaterialTheme.typography.headlineMedium,
            // Pas le gris des cartes : illisible sur la couleur de l'équipe.
            color = if (scoreColor(t, other) == Palette.text) Palette.text else Palette.text.copy(alpha = 0.7f),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            textAlign = TextAlign.Center,
        )
    }
}

/** Score au centre (« 112 – 113 »), ou l'heure du match s'il n'a pas commencé. */
@Composable
fun BigScore(m: MatchDto) {
    if (m.away.score == null || m.home.score == null) {
        Text(m.timeParis, style = MaterialTheme.typography.displayMedium.tabular())
        return
    }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
        val style = MaterialTheme.typography.displayLarge.tabular()
        Text(m.away.score.toString(), style = style, color = scoreColor(m.away, m.home))
        Text("–", style = MaterialTheme.typography.displaySmall, color = Palette.muted)
        Text(m.home.score.toString(), style = style, color = scoreColor(m.home, m.away))
    }
}

/** La une : dernier replay (ou match en direct), aux couleurs des deux équipes. */
@Composable
fun Hero(m: MatchDto, absolute: (String) -> String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    FocusCard(onClick, modifier.fillMaxWidth().height(236.dp)) {
        Box(Modifier.fillMaxSize().background(teamsBrush(m.away, m.home))) {
            Row(Modifier.fillMaxSize().padding(horizontal = 20.dp), verticalAlignment = Alignment.CenterVertically) {
                TeamBlock(m.away, m.home, absolute, Modifier.weight(1f))
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(frenchDay(m.dayParis), style = MaterialTheme.typography.labelLarge, color = Palette.dim)
                    BigScore(m)
                    Spacer(Modifier.height(10.dp))
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Row(
                            Modifier.background(Palette.flame, RoundedCornerShape(20.dp)).padding(start = 12.dp, end = 16.dp, top = 7.dp, bottom = 7.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            if (m.hasReplay) Icon(Icons.Play, null, Modifier.size(18.dp), tint = Palette.bg)
                            Text(if (m.hasReplay) "Voir le replay" else "Voir le match", style = MaterialTheme.typography.labelLarge, color = Palette.bg)
                        }
                        badges(m).filter { it != REPLAY }.forEach { Tag(it) }
                    }
                }
                TeamBlock(m.home, m.away, absolute, Modifier.weight(1f))
            }
        }
    }
}
