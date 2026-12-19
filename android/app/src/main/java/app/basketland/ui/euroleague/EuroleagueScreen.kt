package app.basketland.ui.euroleague

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.tv.material3.Card
import androidx.tv.material3.ListItem
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.data.EuroGame
import app.basketland.data.EuroTeam
import app.basketland.data.EuroleaguePage
import app.basketland.ui.common.CenterMessage
import app.basketland.ui.common.LoadState
import app.basketland.ui.common.PageLoader
import app.basketland.ui.common.TeamLogo
import app.basketland.ui.common.frenchDay

@Composable
private fun EuroLine(t: EuroTeam) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        TeamLogo(t.crest, 32) { it }
        Spacer(Modifier.width(10.dp))
        Text(t.name, modifier = Modifier.weight(1f), maxLines = 1)
        t.score?.let { Text(it.toString(), fontWeight = FontWeight.Bold) }
    }
}

@Composable
private fun EuroCard(g: EuroGame, modifier: Modifier) {
    Card(onClick = {}, modifier = modifier.width(300.dp)) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            EuroLine(g.away)
            EuroLine(g.home)
            Text("${frenchDay(g.dayParis)} · ${g.timeParis} · ${g.roundLabel}", color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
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
        LazyColumn(Modifier.fillMaxSize().padding(start = 32.dp, end = 16.dp), verticalArrangement = Arrangement.spacedBy(20.dp), contentPadding = PaddingValues(vertical = 24.dp)) {
            rows.forEachIndexed { ri, (title, games) ->
                item {
                    Text(title, style = MaterialTheme.typography.headlineSmall)
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(16.dp), contentPadding = PaddingValues(vertical = 8.dp, horizontal = 4.dp)) {
                        items(games) { g -> EuroCard(g, if (ri == 0 && g === games.first()) Modifier.focusRequester(focus) else Modifier) }
                    }
                }
            }
            if (page.standings.isNotEmpty()) {
                item { Text("Classement", style = MaterialTheme.typography.headlineSmall) }
                items(page.standings) { s ->
                    ListItem(
                        selected = false,
                        onClick = {},
                        modifier = if (rows.isEmpty() && s === page.standings.first()) Modifier.focusRequester(focus) else Modifier,
                        leadingContent = { Text(s.position.toString()) },
                        headlineContent = { Text(s.name) },
                        trailingContent = { Text("${s.wins}-${s.losses}   ${if (s.diff > 0) "+" else ""}${s.diff}") },
                    )
                }
            }
        }
        LaunchedEffect(page) { runCatching { focus.requestFocus() } }
    }
}
