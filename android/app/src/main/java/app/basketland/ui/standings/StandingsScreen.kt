package app.basketland.ui.standings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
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
import androidx.tv.material3.ListItem
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.data.StandingRow
import app.basketland.data.StandingsPage
import app.basketland.ui.common.LoadState
import app.basketland.ui.common.PageLoader
import app.basketland.ui.common.TeamLogo

/** Conférences dans l'ordre du serveur, équipes triées par rang (`seed`). */
fun standingsRows(p: StandingsPage): List<Pair<String, List<StandingRow>>> =
    p.conferences.map { it.conference to it.rows.sortedBy { r -> r.seed } }

@Composable
private fun RowLine(r: StandingRow, absolute: (String) -> String, modifier: Modifier) {
    ListItem(
        selected = false,
        onClick = {},
        modifier = modifier,
        leadingContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(r.seed.toString(), modifier = Modifier.width(28.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
                TeamLogo("/logos/nba/96/${r.abbr.lowercase()}.webp", 32, absolute)
            }
        },
        headlineContent = { Text(r.name, fontWeight = FontWeight.SemiBold) },
        trailingContent = {
            Text("${r.wins}-${r.losses}   ${r.pct}   ${r.gb}   ${r.streak}   ${r.last10}", color = MaterialTheme.colorScheme.onSurfaceVariant)
        },
    )
}

@Composable
fun StandingsScreen(vm: PageLoader<StandingsPage>, absolute: (String) -> String) {
    val state by vm.state.collectAsState()
    LoadState(state, onRetry = vm::reload) { page ->
        val focus = remember { FocusRequester() }
        Row(Modifier.fillMaxSize().padding(start = 32.dp, top = 24.dp, end = 16.dp), horizontalArrangement = Arrangement.spacedBy(24.dp)) {
            standingsRows(page).forEachIndexed { ci, (title, rows) ->
                Column(Modifier.weight(1f)) {
                    Text(title, style = MaterialTheme.typography.headlineSmall)
                    Text("V-D   %   Écart   Série   10 derniers", color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.align(Alignment.End))
                    Spacer(Modifier.width(8.dp))
                    LazyColumn(contentPadding = PaddingValues(vertical = 8.dp)) {
                        itemsIndexed(rows, key = { _, r -> r.abbr }) { i, r ->
                            RowLine(r, absolute, if (ci == 0 && i == 0) Modifier.focusRequester(focus) else Modifier)
                        }
                    }
                }
            }
        }
        LaunchedEffect(page) { runCatching { focus.requestFocus() } }
    }
}
