package app.basketland.ui.home

import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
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
import app.basketland.ui.common.MatchStrip
import app.basketland.ui.common.Scoreboard
import app.basketland.ui.common.dayTitle
import app.basketland.ui.theme.Palette

/** Une rangée de l'accueil. [dated] : elle mélange les jours, chaque carte porte sa date. */
data class HomeRow(val title: String, val games: List<MatchDto>, val dated: Boolean = false) {
    fun key(m: MatchDto) = "$title/${m.id}"
}

fun homeRows(home: HomePage): List<HomeRow> = buildList {
    add(HomeRow("En direct", home.live))
    add(HomeRow("Replays", home.replays, dated = true))
    home.days.forEach { add(HomeRow(dayTitle(it.key, home.today), it.games)) }
}.filter { it.games.isNotEmpty() }

/** Une rangée titrée de cartes. La carte [target] reçoit [focus]. */
@Composable
fun MatchRow(
    row: HomeRow,
    absolute: (String) -> String,
    target: String?,
    focus: FocusRequester,
    onFocus: (MatchDto) -> Unit = {},
    onOpen: (MatchDto) -> Unit,
) {
    Column {
        Row(Modifier.padding(start = EDGE), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(row.title, Modifier.alignByBaseline(), style = MaterialTheme.typography.headlineSmall)
            Text(
                if (row.games.size == 1) "1 match" else "${row.games.size} matchs",
                Modifier.alignByBaseline(),
                Palette.dim,
                style = MaterialTheme.typography.labelLarge,
            )
        }
        CardRow {
            items(row.games, key = { it.id }) { m ->
                val mod = if (row.key(m) == target) Modifier.focusRequester(focus) else Modifier
                MatchCard(m, absolute, mod.onFocusChanged { if (it.isFocused) onFocus(m) }, row.dated) { onOpen(m) }
            }
        }
    }
}

/**
 * Accueil : en haut, le match sélectionné en grand ; dessous, une rangée entière à la fois. Le
 * tableau ne défile pas : rien n'est coupé en haut, et les cartes n'ont pas à tout dire.
 */
@Composable
fun HomeScreen(vm: HomeViewModel, absolute: (String) -> String, onOpen: (Int) -> Unit) {
    val state by vm.state.collectAsState()
    // Gardée au retour d'une fiche : on retrouve la carte qu'on avait ouverte.
    var last by rememberSaveable { mutableStateOf<String?>(null) }
    LoadState(state, onRetry = vm::reload) { home ->
        val rows = remember(home) { homeRows(home) }
        if (rows.isEmpty()) {
            CenterMessage("Aucun match pour l'instant")
            return@LoadState
        }
        val first = remember(home) {
            rows.firstNotNullOfOrNull { r -> r.games.firstOrNull { r.key(it) == last }?.let { r to it } } ?: (rows[0] to rows[0].games[0])
        }
        val target = first.first.key(first.second)
        var shown by remember(home) { mutableStateOf(first.second) }
        val focus = remember { FocusRequester() }
        Column(Modifier.fillMaxSize()) {
            Crossfade(shown, animationSpec = tween(180), label = "match") { m ->
                Column {
                    Scoreboard(m, absolute, 232.dp)
                    MatchStrip(m)
                }
            }
            // La rangée de la carte sélectionnée se cale sous le tableau, titre compris.
            AlignFocus(ROW_TOP + 38.dp) {
                LazyColumn(
                    Modifier.fillMaxWidth().weight(1f),
                    verticalArrangement = Arrangement.spacedBy(18.dp),
                    // En bas : de quoi caler aussi la dernière rangée tout en haut.
                    contentPadding = PaddingValues(top = ROW_TOP, bottom = 72.dp),
                ) {
                    items(rows, key = { it.title }) { row ->
                        MatchRow(row, absolute, target, focus, { shown = it; last = row.key(it) }) { onOpen(it.id) }
                    }
                }
            }
        }
        LaunchedEffect(home) {
            // Les cartes n'existent qu'après la première mise en page de la liste.
            repeat(10) {
                if (runCatching { focus.requestFocus() }.isSuccess) return@LaunchedEffect
                withFrameNanos { }
            }
        }
    }
}

private val ROW_TOP = 16.dp
