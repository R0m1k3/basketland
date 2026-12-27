package app.basketland.ui.standings

import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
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
import app.basketland.data.StandingRow
import app.basketland.data.StandingsPage
import app.basketland.data.Team
import app.basketland.ui.common.AlignFocus
import app.basketland.ui.common.EDGE
import app.basketland.ui.common.LoadState
import app.basketland.ui.common.PageLoader
import app.basketland.ui.common.TeamLogo
import app.basketland.ui.common.localLogo
import app.basketland.ui.theme.Palette
import app.basketland.ui.theme.tabular
import app.basketland.ui.theme.teamStyle

/** Conférences dans l'ordre du serveur, équipes triées par rang (`seed`). */
fun standingsRows(p: StandingsPage): List<Pair<String, List<StandingRow>>> =
    p.conferences.map { it.conference to it.rows.sortedBy { r -> r.seed } }

private val COLS = listOf("V" to 28, "D" to 28, "%" to 46, "Écart" to 46, "Série" to 42)

/** « W3 » devient « V3 », « L2 » devient « D2 », comme sur le site. */
fun frenchStreak(s: String): String = when (s.firstOrNull()) {
    'W', 'w' -> "V" + s.drop(1)
    'L', 'l' -> "D" + s.drop(1)
    else -> s.ifEmpty { "–" }
}

private fun cells(r: StandingRow) = listOf(r.wins.toString(), r.losses.toString(), r.pct, r.gb.replace('.', ','), frenchStreak(r.streak))

@Composable
private fun Cells(values: List<String>, color: Color) {
    val style = MaterialTheme.typography.labelMedium.tabular()
    values.forEachIndexed { i, v -> Text(v, style = style, color = color, textAlign = TextAlign.End, maxLines = 1, modifier = Modifier.width(COLS[i].second.dp)) }
}

/** Équipe sélectionnable (pour faire défiler), sans action. */
@Composable
private fun RowLine(r: StandingRow, absolute: (String) -> String, modifier: Modifier) {
    var focused by remember { mutableStateOf(false) }
    val nick = teamStyle(Team(abbr = r.abbr, name = r.name)).nick
    Row(
        modifier.fillMaxWidth().onFocusChanged { focused = it.isFocused }
            .background(if (focused) Palette.ink700 else Color.Transparent, RoundedCornerShape(8.dp))
            .focusable().height(40.dp).padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(r.seed.toString(), style = MaterialTheme.typography.labelLarge.tabular(), color = Palette.muted, modifier = Modifier.width(24.dp))
        TeamLogo(localLogo(r.abbr), 28.dp) { it }
        Text(nick.uppercase(), style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).padding(start = 8.dp))
        Cells(cells(r), if (focused) Palette.text else Palette.dim)
    }
}

@Composable
fun StandingsScreen(vm: PageLoader<StandingsPage>, absolute: (String) -> String) {
    val state by vm.state.collectAsState()
    LoadState(state, onRetry = vm::reload) { page ->
        val focus = remember { FocusRequester() }
        Row(Modifier.fillMaxSize().padding(start = EDGE, top = 28.dp, end = EDGE), horizontalArrangement = Arrangement.spacedBy(28.dp)) {
            standingsRows(page).forEachIndexed { ci, (title, rows) ->
                Column(Modifier.weight(1f)) {
                    Row(Modifier.padding(horizontal = 10.dp), verticalAlignment = Alignment.Bottom) {
                        Text(title.removePrefix("Conférence "), style = MaterialTheme.typography.headlineMedium, maxLines = 1, modifier = Modifier.weight(1f))
                        Cells(COLS.map { it.first }, Palette.muted)
                    }
                    AlignFocus(120.dp) {
                        LazyColumn(contentPadding = PaddingValues(top = 6.dp, bottom = 28.dp)) {
                            itemsIndexed(rows, key = { _, r -> r.abbr }) { i, r ->
                                RowLine(r, absolute, if (ci == 0 && i == 0) Modifier.focusRequester(focus) else Modifier)
                            }
                        }
                    }
                }
            }
        }
        LaunchedEffect(page) { runCatching { focus.requestFocus() } }
    }
}
