package app.basketland.ui.match

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.data.Linescore
import app.basketland.data.PlayerPrefs
import app.basketland.ui.Version
import app.basketland.ui.common.EDGE
import app.basketland.ui.common.LoadState
import app.basketland.ui.common.PillButton
import app.basketland.ui.common.frenchDay
import app.basketland.ui.common.statusLine
import app.basketland.ui.home.BigScore
import app.basketland.ui.home.TeamBlock
import app.basketland.ui.home.teamsBrush
import app.basketland.ui.theme.Icons
import app.basketland.ui.theme.Palette
import app.basketland.ui.theme.tabular

/** mm:ss ou h:mm:ss. */
fun clock(sec: Long): String {
    val h = sec / 3600
    val m = (sec % 3600) / 60
    val s = sec % 60
    return if (h > 0) "%d:%02d:%02d".format(h, m, s) else "%d:%02d".format(m, s)
}

@Composable
private fun LinescoreTable(l: Linescore, away: String, home: String) {
    val cell = Modifier.width(48.dp)
    @Composable
    fun line(name: String, cells: List<String>, total: String, head: Boolean = false) = Row(verticalAlignment = Alignment.CenterVertically) {
        val style = (if (head) MaterialTheme.typography.labelMedium else MaterialTheme.typography.titleMedium).tabular()
        val color = if (head) Palette.muted else Palette.dim
        Text(name, style = style, color = Palette.text, modifier = Modifier.width(56.dp))
        cells.forEach { Text(it, style = style, color = color, textAlign = TextAlign.Center, modifier = cell) }
        Text(total, style = style, color = if (head) Palette.muted else Palette.text, textAlign = TextAlign.Center, modifier = Modifier.width(60.dp))
    }
    Column {
        line("", l.periods.map { it.label }, "Total", head = true)
        line(away, l.periods.map { it.away?.toString() ?: "-" }, l.away?.toString() ?: "-")
        line(home, l.periods.map { it.home?.toString() ?: "-" }, l.home?.toString() ?: "-")
    }
}

/**
 * Fiche match : affiche aux couleurs des équipes, quarts-temps, choix de la version (celles qui ne
 * sont pas prêtes gardent leur état affiché, sans focus), puis lecture. La version se change aussi
 * pendant la lecture.
 */
@Composable
fun MatchScreen(vm: MatchViewModel, absolute: (String) -> String, resumeSec: Long?, prefs: PlayerPrefs, onPlay: (Version, Long) -> Unit) {
    val state by vm.state.collectAsState()
    LoadState(state, onRetry = vm::reload) { view ->
        val m = view.page.match
        var chosen by remember(view) { mutableStateOf(defaultVersion(view.versions, prefs.version)) }
        val firstAction = remember { FocusRequester() }
        Column(
            Modifier.fillMaxSize().padding(start = EDGE, end = EDGE, top = 28.dp, bottom = 28.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            Box(Modifier.fillMaxWidth().height(220.dp).clip(RoundedCornerShape(12.dp)).background(teamsBrush(m.away, m.home))) {
                Row(Modifier.fillMaxSize().padding(horizontal = 20.dp), verticalAlignment = Alignment.CenterVertically) {
                    TeamBlock(m.away, m.home, absolute, Modifier.weight(1f))
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        Text(frenchDay(m.dayParis), style = MaterialTheme.typography.labelLarge, color = Palette.dim)
                        BigScore(m)
                        Text(
                            statusLine(m),
                            style = MaterialTheme.typography.labelLarge,
                            color = if (m.status == "live") Palette.live else Palette.dim,
                        )
                    }
                    TeamBlock(m.home, m.away, absolute, Modifier.weight(1f))
                }
            }
            view.page.linescore?.takeIf { it.periods.isNotEmpty() }?.let { LinescoreTable(it, m.away.abbr, m.home.abbr) }
            if (view.versions.isEmpty()) {
                Text("Pas encore de replay pour ce match", style = MaterialTheme.typography.titleLarge, color = Palette.dim)
                return@Column
            }
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                view.versions.forEach { o ->
                    PillButton(
                        o.label,
                        onClick = { chosen = o.version; prefs.version = o.version },
                        enabled = o.playable,
                        selected = o.version == chosen,
                    )
                }
            }
            val v = chosen
            if (v != null) {
                Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                    if (resumeSec != null) {
                        PillButton("Reprendre à ${clock(resumeSec)}", Icons.Play, { onPlay(v, resumeSec) }, Modifier.focusRequester(firstAction))
                        PillButton("Depuis le début", Icons.Back10, { onPlay(v, 0) })
                    } else {
                        PillButton("Lecture", Icons.Play, { onPlay(v, 0) }, Modifier.focusRequester(firstAction))
                    }
                }
            }
        }
        LaunchedEffect(view) { runCatching { firstAction.requestFocus() } }
    }
}
