package app.basketland.ui.euroleague

import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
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
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.data.EuroGame
import app.basketland.data.EuroStanding
import app.basketland.data.EuroTeam
import app.basketland.data.EuroleaguePage
import app.basketland.ui.common.AlignFocus
import app.basketland.ui.common.CardRow
import app.basketland.ui.common.CenterMessage
import app.basketland.ui.common.EDGE
import app.basketland.ui.common.FocusCard
import app.basketland.ui.common.LoadState
import app.basketland.ui.common.PageLoader
import app.basketland.ui.common.TeamLogo
import app.basketland.ui.common.frenchDay
import app.basketland.ui.theme.Palette
import app.basketland.ui.theme.tabular

private val EURO_CARD = 300.dp

@Composable
private fun EuroLine(t: EuroTeam, other: EuroTeam) {
    val lost = t.score != null && other.score != null && t.score < other.score
    val color = if (lost) Palette.muted else Palette.text
    Row(verticalAlignment = Alignment.CenterVertically) {
        TeamLogo(t.crest, 30.dp) { it }
        Text(t.name.uppercase(), style = MaterialTheme.typography.titleMedium, color = color, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).padding(horizontal = 10.dp))
        t.score?.let { Text(it.toString(), style = MaterialTheme.typography.headlineSmall.tabular(), color = color) }
    }
}

@Composable
private fun EuroCard(g: EuroGame, modifier: Modifier) {
    FocusCard({}, modifier.width(EURO_CARD)) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            EuroLine(g.away, g.home)
            EuroLine(g.home, g.away)
            Text(
                listOf(frenchDay(g.dayParis), g.timeParis, g.roundLabel).filter { it.isNotBlank() }.joinToString(" · "),
                style = MaterialTheme.typography.labelMedium, color = Palette.muted, maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun StandingLine(s: EuroStanding, modifier: Modifier) {
    var focused by remember { mutableStateOf(false) }
    val num = MaterialTheme.typography.labelLarge.tabular()
    Row(
        modifier.width(560.dp).onFocusChanged { focused = it.isFocused }
            .background(if (focused) Palette.ink700 else Color.Transparent, RoundedCornerShape(8.dp))
            .focusable().height(40.dp).padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(s.position.toString(), style = num, color = Palette.muted, modifier = Modifier.width(32.dp))
        TeamLogo(s.crest, 26.dp) { it }
        Text(s.name.uppercase(), style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).padding(start = 10.dp))
        Text("${s.wins} V", style = num, color = Palette.dim, textAlign = TextAlign.End, modifier = Modifier.width(56.dp))
        Text("${s.losses} D", style = num, color = Palette.dim, textAlign = TextAlign.End, modifier = Modifier.width(56.dp))
        Text((if (s.diff > 0) "+" else "") + s.diff, style = num, color = Palette.dim, textAlign = TextAlign.End, modifier = Modifier.width(64.dp))
    }
}

@Composable
fun EuroleagueScreen(vm: PageLoader<EuroleaguePage>) {
    val state by vm.state.collectAsState()
    LoadState(state, onRetry = vm::reload) { page ->
        if (page.upcoming.isEmpty() && page.results.isEmpty() && page.standings.isEmpty()) {
            CenterMessage("Pas de données Euroleague pour l'instant")
            return@LoadState
        }
        val focus = remember { FocusRequester() }
        val rows = listOf("À venir" to page.upcoming, "Résultats" to page.results).filter { it.second.isNotEmpty() }
        AlignFocus(66.dp) {
            LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(vertical = 28.dp)) {
                rows.forEachIndexed { ri, (title, games) ->
                    item(key = title) {
                        Column(Modifier.padding(bottom = 14.dp)) {
                            Text(title, style = MaterialTheme.typography.headlineSmall, modifier = Modifier.padding(start = EDGE))
                            CardRow(EURO_CARD) {
                                items(games) { g -> EuroCard(g, if (ri == 0 && g === games.first()) Modifier.focusRequester(focus) else Modifier) }
                            }
                        }
                    }
                }
                if (page.standings.isNotEmpty()) {
                    item(key = "classement") { Text("Classement", style = MaterialTheme.typography.headlineSmall, modifier = Modifier.padding(start = EDGE, bottom = 8.dp)) }
                    items(page.standings) { s ->
                        StandingLine(s, Modifier.padding(start = EDGE).let { if (rows.isEmpty() && s === page.standings.first()) it.focusRequester(focus) else it })
                    }
                }
            }
        }
        LaunchedEffect(page) { runCatching { focus.requestFocus() } }
    }
}
