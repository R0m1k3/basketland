package app.basketland.ui.home

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.unit.dp
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.data.MatchDto
import app.basketland.ui.common.CenterMessage
import app.basketland.ui.common.LoadState
import app.basketland.ui.common.MatchCard
import app.basketland.ui.common.frenchDay

/** Une rangée titrée de cartes. [first] reçoit le focus initial si fourni. */
@Composable
fun MatchRow(title: String, games: List<MatchDto>, absolute: (String) -> String, first: FocusRequester?, onOpen: (MatchDto) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(title, style = MaterialTheme.typography.headlineSmall)
        LazyRow(horizontalArrangement = Arrangement.spacedBy(16.dp), contentPadding = PaddingValues(vertical = 8.dp, horizontal = 4.dp)) {
            items(games, key = { it.id }) { m ->
                val mod = if (first != null && m === games.first()) Modifier.focusRequester(first) else Modifier
                MatchCard(m, absolute, mod) { onOpen(m) }
            }
        }
    }
}

@Composable
fun HomeScreen(vm: HomeViewModel, absolute: (String) -> String, onOpen: (Int) -> Unit) {
    val state by vm.state.collectAsState()
    LoadState(state, onRetry = vm::reload) { home ->
        val rows = buildList {
            if (home.live.isNotEmpty()) add("En direct" to home.live)
            if (home.replays.isNotEmpty()) add("Replays" to home.replays)
            home.days.filter { it.games.isNotEmpty() }.forEach { add(frenchDay(it.key) to it.games) }
        }
        if (rows.isEmpty()) {
            CenterMessage("Aucun match pour l'instant")
            return@LoadState
        }
        val focus = remember { FocusRequester() }
        LazyColumn(Modifier.fillMaxSize().padding(start = 32.dp, end = 16.dp), verticalArrangement = Arrangement.spacedBy(24.dp), contentPadding = PaddingValues(vertical = 24.dp)) {
            items(rows.size) { i ->
                MatchRow(rows[i].first, rows[i].second, absolute, if (i == 0) focus else null) { onOpen(it.id) }
            }
        }
        LaunchedEffect(home) { runCatching { focus.requestFocus() } }
    }
}
