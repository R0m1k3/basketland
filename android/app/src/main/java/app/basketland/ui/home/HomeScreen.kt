package app.basketland.ui.home

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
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
import app.basketland.data.HomePage
import app.basketland.data.MatchDto
import app.basketland.ui.common.AlignFocus
import app.basketland.ui.common.CardRow
import app.basketland.ui.common.CenterMessage
import app.basketland.ui.common.EDGE
import app.basketland.ui.common.LoadState
import app.basketland.ui.common.MatchCard
import app.basketland.ui.common.frenchDay

/** Accueil : le match à la une, puis les rangées. La une n'est pas répétée dans sa rangée. */
data class HomeLayout(val hero: MatchDto?, val rows: List<Pair<String, List<MatchDto>>>)

fun homeLayout(home: HomePage): HomeLayout {
    val hero = home.live.firstOrNull() ?: home.replays.firstOrNull()
    val rows = buildList {
        add("En direct" to home.live)
        add("Replays" to home.replays)
        home.days.forEach { add(frenchDay(it.key) to it.games) }
    }
    return HomeLayout(hero, rows.map { (t, g) -> t to g.filter { it.id != hero?.id } }.filter { it.second.isNotEmpty() })
}

/** Une rangée titrée de cartes. [first] reçoit le focus initial si fourni. */
@Composable
fun MatchRow(title: String, games: List<MatchDto>, absolute: (String) -> String, first: FocusRequester?, onOpen: (MatchDto) -> Unit) {
    Column {
        Text(title, style = MaterialTheme.typography.headlineSmall, modifier = Modifier.padding(start = EDGE))
        CardRow {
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
        val layout = remember(home) { homeLayout(home) }
        if (layout.hero == null && layout.rows.isEmpty()) {
            CenterMessage("Aucun match pour l'instant")
            return@LoadState
        }
        val focus = remember { FocusRequester() }
        // Le titre de la rangée reste visible au-dessus de la carte sélectionnée.
        AlignFocus(66.dp) {
            LazyColumn(
                Modifier.fillMaxSize(),
                verticalArrangement = Arrangement.spacedBy(14.dp),
                contentPadding = PaddingValues(top = 28.dp, bottom = 28.dp),
            ) {
                layout.hero?.let { m ->
                    item(key = "une") {
                        Hero(m, absolute, Modifier.padding(horizontal = EDGE).focusRequester(focus)) { onOpen(m.id) }
                    }
                }
                items(layout.rows.size, key = { layout.rows[it].first }) { i ->
                    val (title, games) = layout.rows[i]
                    MatchRow(title, games, absolute, if (layout.hero == null && i == 0) focus else null) { onOpen(it.id) }
                }
            }
        }
        LaunchedEffect(home) { runCatching { focus.requestFocus() } }
    }
}
