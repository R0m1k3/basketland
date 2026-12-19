package app.basketland.ui.common

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.tv.material3.Border
import androidx.tv.material3.Card
import androidx.tv.material3.CardDefaults
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.data.MatchDto
import app.basketland.data.Team
import coil.compose.AsyncImage

/** Logo d'équipe (chemin du serveur ou URL), carré. */
@Composable
fun TeamLogo(url: String?, size: Int = 40, absolute: (String) -> String) {
    if (url.isNullOrEmpty()) Spacer(Modifier.size(size.dp))
    else AsyncImage(model = absolute(url), contentDescription = null, modifier = Modifier.size(size.dp))
}

@Composable
private fun TeamLine(t: Team, absolute: (String) -> String) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        TeamLogo(t.logo, 36, absolute)
        Spacer(Modifier.width(10.dp))
        Text(t.name, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        t.score?.let { Text(it.toString(), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold) }
    }
}

/** Carte de match : équipes, scores, état, pastilles ; bordure orange épaisse au focus. */
@Composable
fun MatchCard(m: MatchDto, absolute: (String) -> String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Card(
        onClick = onClick,
        modifier = modifier.width(300.dp),
        border = CardDefaults.border(
            focusedBorder = Border(BorderStroke(3.dp, MaterialTheme.colorScheme.primary), shape = RoundedCornerShape(12.dp)),
        ),
        shape = CardDefaults.shape(RoundedCornerShape(12.dp)),
    ) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            TeamLine(m.away, absolute)
            TeamLine(m.home, absolute)
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(statusLine(m), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.weight(1f))
                badges(m).forEach { b ->
                    Spacer(Modifier.width(6.dp))
                    Text(
                        b,
                        style = MaterialTheme.typography.labelMedium,
                        color = MaterialTheme.colorScheme.onPrimary,
                        modifier = Modifier.background(MaterialTheme.colorScheme.primary, RoundedCornerShape(6.dp)).padding(horizontal = 6.dp, vertical = 2.dp),
                    )
                }
            }
        }
    }
}
