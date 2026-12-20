package app.basketland.ui.match

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.tv.material3.Button
import androidx.tv.material3.ButtonDefaults
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.OutlinedButton
import androidx.tv.material3.Text
import app.basketland.data.Linescore
import app.basketland.data.Team
import app.basketland.ui.Version
import app.basketland.ui.common.LoadState
import app.basketland.ui.common.TeamLogo
import app.basketland.ui.common.frenchDay
import app.basketland.ui.common.statusLine

/** mm:ss ou h:mm:ss. */
fun clock(sec: Long): String {
    val h = sec / 3600
    val m = (sec % 3600) / 60
    val s = sec % 60
    return if (h > 0) "%d:%02d:%02d".format(h, m, s) else "%d:%02d".format(m, s)
}

@Composable
private fun TeamBlock(t: Team, absolute: (String) -> String) {
    Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.width(260.dp)) {
        TeamLogo(t.logo, 96, absolute)
        Text(t.name, style = MaterialTheme.typography.titleLarge)
    }
}

@Composable
private fun LinescoreTable(l: Linescore, away: String, home: String) {
    val cell = Modifier.width(56.dp)
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row {
            Spacer(Modifier.width(72.dp))
            l.periods.forEach { Text(it.label, modifier = cell, color = MaterialTheme.colorScheme.onSurfaceVariant) }
            Text("Total", modifier = cell, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Row {
            Text(away, modifier = Modifier.width(72.dp), fontWeight = FontWeight.Bold)
            l.periods.forEach { Text(it.away?.toString() ?: "-", modifier = cell) }
            Text(l.away?.toString() ?: "-", modifier = cell, fontWeight = FontWeight.Bold)
        }
        Row {
            Text(home, modifier = Modifier.width(72.dp), fontWeight = FontWeight.Bold)
            l.periods.forEach { Text(it.home?.toString() ?: "-", modifier = cell) }
            Text(l.home?.toString() ?: "-", modifier = cell, fontWeight = FontWeight.Bold)
        }
    }
}

/**
 * Fiche match : équipes et score, quarts, choix de la version (les versions pas encore prêtes
 * sont affichées avec leur état, sans focus), puis « Reprendre à … » et « Depuis le début ».
 */
@Composable
fun MatchScreen(vm: MatchViewModel, absolute: (String) -> String, resumeSec: Long?, onPlay: (Version, Long) -> Unit) {
    val state by vm.state.collectAsState()
    LoadState(state, onRetry = vm::reload) { view ->
        val m = view.page.match
        val playable = view.versions.filter { it.playable }
        var chosen by remember(view) { mutableStateOf(playable.firstOrNull()?.version) }
        val firstAction = remember { FocusRequester() }
        Column(
            Modifier.fillMaxSize().padding(horizontal = 48.dp, vertical = 32.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            Text(frenchDay(m.dayParis) + " · " + statusLine(m), color = MaterialTheme.colorScheme.onSurfaceVariant)
            Row(verticalAlignment = Alignment.CenterVertically) {
                TeamBlock(m.away, absolute)
                Text(
                    if (m.away.score != null && m.home.score != null) "${m.away.score} – ${m.home.score}" else "–",
                    fontSize = 56.sp, fontWeight = FontWeight.Bold,
                )
                TeamBlock(m.home, absolute)
            }
            view.page.linescore?.takeIf { it.periods.isNotEmpty() }?.let { LinescoreTable(it, m.away.abbr, m.home.abbr) }
            if (view.versions.isEmpty()) {
                Text("Pas encore de replay", style = MaterialTheme.typography.titleLarge)
                return@Column
            }
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                view.versions.forEach { o ->
                    if (o.playable) {
                        val selected = o.version == chosen
                        OutlinedButton(
                            onClick = { chosen = o.version },
                            colors = if (selected) ButtonDefaults.colors(containerColor = MaterialTheme.colorScheme.primary.copy(alpha = 0.35f)) else ButtonDefaults.colors(),
                        ) { Text((if (selected) "✓ " else "") + o.label) }
                    } else {
                        Text(
                            o.label,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.background(MaterialTheme.colorScheme.surface, RoundedCornerShape(20.dp)).padding(horizontal = 16.dp, vertical = 10.dp),
                        )
                    }
                }
            }
            val v = chosen
            if (v != null) {
                Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                    if (resumeSec != null) {
                        Button(onClick = { onPlay(v, resumeSec) }, modifier = Modifier.focusRequester(firstAction)) { Text("▶ Reprendre à ${clock(resumeSec)}") }
                        OutlinedButton(onClick = { onPlay(v, 0) }) { Text("Depuis le début") }
                    } else {
                        Button(onClick = { onPlay(v, 0) }, modifier = Modifier.focusRequester(firstAction)) { Text("▶ Lecture") }
                    }
                }
            }
        }
        LaunchedEffect(view) { runCatching { firstAction.requestFocus() } }
    }
}
