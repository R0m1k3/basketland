package app.basketland.ui.day

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.unit.dp
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.ui.common.AlignFocus
import app.basketland.ui.common.CARD_WIDTH
import app.basketland.ui.common.CenterMessage
import app.basketland.ui.common.EDGE
import app.basketland.ui.common.LoadState
import app.basketland.ui.common.MatchCard
import app.basketland.ui.common.PillButton
import app.basketland.ui.common.frenchDay
import app.basketland.ui.theme.Icons
import app.basketland.ui.theme.Palette

@Composable
fun DayScreen(vm: DayViewModel, absolute: (String) -> String, onOpen: (Int) -> Unit) {
    val state by vm.state.collectAsState()
    LoadState(state, onRetry = vm::reload) { page ->
        val day = page.day
        val firstCard = remember { FocusRequester() }
        val nav = remember { FocusRequester() }
        val games = day?.games.orEmpty()
        Column(Modifier.fillMaxSize()) {
            Row(
                Modifier.padding(start = EDGE, top = 28.dp, end = EDGE, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                PillButton("Veille", Icons.Previous, vm::previous, Modifier.focusRequester(nav), enabled = day?.prev != null)
                PillButton("Lendemain", Icons.Next, vm::next, enabled = day?.next != null)
                Text(frenchDay(page.selected ?: ""), style = MaterialTheme.typography.headlineLarge, modifier = Modifier.weight(1f))
                if (games.isNotEmpty()) {
                    Text(if (games.size == 1) "1 match" else "${games.size} matchs", style = MaterialTheme.typography.bodyLarge, color = Palette.muted)
                }
            }
            if (games.isEmpty()) {
                CenterMessage("Aucun match ce jour-là")
            } else {
                AlignFocus(24.dp) {
                    LazyVerticalGrid(
                        columns = GridCells.FixedSize(CARD_WIDTH),
                        horizontalArrangement = Arrangement.spacedBy(EDGE),
                        verticalArrangement = Arrangement.spacedBy(20.dp),
                        contentPadding = PaddingValues(start = EDGE, end = EDGE, top = 12.dp, bottom = 28.dp),
                    ) {
                        items(games, key = { it.id }) { m ->
                            val mod = if (m === games.first()) Modifier.focusRequester(firstCard) else Modifier
                            MatchCard(m, absolute, mod) { onOpen(m.id) }
                        }
                    }
                }
            }
            LaunchedEffect(page) { runCatching { if (games.isEmpty()) nav.requestFocus() else firstCard.requestFocus() } }
        }
    }
}
