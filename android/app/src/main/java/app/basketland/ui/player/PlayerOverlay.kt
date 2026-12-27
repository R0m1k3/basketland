package app.basketland.ui.player

import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.ui.common.PillButton
import app.basketland.ui.match.clock
import app.basketland.ui.theme.Icons
import app.basketland.ui.theme.Palette
import app.basketland.ui.theme.tabular

/** Ce que montre le lecteur par-dessus l'image. */
enum class Panel { NONE, TIMELINE, CONTROLS, SETTINGS }

data class PlayerTime(val position: Long, val buffered: Long, val duration: Long?, val seeking: Boolean = false)

/** Un réglage : ses choix, celui en cours. */
data class Choice(val label: String, val selected: Boolean, val onClick: () -> Unit)
data class Setting(val title: String, val hint: String? = null, val choices: List<Choice>)

private val MARGIN = 48.dp

/** Bas de l'image assombri : les commandes restent lisibles sur un parquet clair. */
private val SCRIM = Brush.verticalGradient(listOf(Color.Transparent, Palette.bg.copy(alpha = 0.75f), Palette.bg.copy(alpha = 0.96f)))

@Composable
private fun Timeline(t: PlayerTime, focused: Boolean) {
    val total = (t.duration ?: 0L).coerceAtLeast(1)
    fun part(sec: Long) = (sec.toFloat() / total).coerceIn(0f, 1f)
    val h = if (focused) 8.dp else 5.dp
    BoxWithConstraints(Modifier.fillMaxWidth().height(18.dp), contentAlignment = Alignment.CenterStart) {
        Box(Modifier.fillMaxWidth().height(h).background(Color.White.copy(alpha = 0.22f), CircleShape))
        Box(Modifier.fillMaxWidth(part(t.buffered)).height(h).background(Color.White.copy(alpha = 0.32f), CircleShape))
        Box(Modifier.fillMaxWidth(part(t.position)).height(h).background(Palette.flame, CircleShape))
        if (focused || t.seeking) {
            Box(Modifier.offset(x = maxWidth * part(t.position) - 9.dp).size(18.dp).background(Palette.text, CircleShape))
        }
    }
}

@Composable
private fun Times(t: PlayerTime) {
    val style = MaterialTheme.typography.titleLarge.tabular()
    Row(Modifier.fillMaxWidth()) {
        Text(clock(t.position), style = style, color = Palette.text)
        Spacer(Modifier.weight(1f))
        t.duration?.let { Text(clock(it), style = style, color = Palette.dim) }
    }
}

/**
 * Barre du bas. [onSeek] : gauche / droite quand la barre de temps est sélectionnée (nombre de
 * répétitions de la touche, sens).
 */
@Composable
fun PlayerBar(
    title: String,
    status: String,
    version: String,
    time: PlayerTime,
    playing: Boolean,
    full: Boolean,
    onSeek: (Int, Int) -> Unit,
    onToggle: () -> Unit,
    onVersion: (() -> Unit)?,
    onSettings: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier.fillMaxWidth().background(SCRIM).padding(start = MARGIN, end = MARGIN, top = 72.dp, bottom = 28.dp)) {
        if (full) {
            Row(verticalAlignment = Alignment.Bottom) {
                Text(title, style = MaterialTheme.typography.headlineLarge, modifier = Modifier.weight(1f), maxLines = 1)
                Text(status, style = MaterialTheme.typography.labelLarge, color = Palette.dim)
            }
            Spacer(Modifier.height(10.dp))
        }
        var focused by remember { mutableStateOf(false) }
        Box(
            Modifier.fillMaxWidth()
                .onFocusChanged { focused = it.isFocused }
                .onKeyEvent { e ->
                    val dir = when (e.key) {
                        Key.DirectionLeft -> -1
                        Key.DirectionRight -> 1
                        else -> return@onKeyEvent false
                    }
                    if (e.type == KeyEventType.KeyDown) onSeek(dir, e.nativeKeyEvent.repeatCount)
                    true
                }
                .focusable(full),
        ) { Timeline(time, focused) }
        Times(time)
        if (full) {
            val play = remember { FocusRequester() }
            Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                PillButton(
                    if (playing) "Pause" else "Lecture",
                    if (playing) Icons.Pause else Icons.Play,
                    onToggle,
                    Modifier.focusRequester(play),
                )
                PillButton("10 s", Icons.Back10, { onSeek(-1, 0) }, description = "Reculer de 10 secondes")
                PillButton("10 s", Icons.Forward10, { onSeek(1, 0) }, description = "Avancer de 10 secondes")
                Spacer(Modifier.weight(1f))
                if (onVersion != null) PillButton(version, onClick = onVersion)
                PillButton("Réglages", Icons.Tune, onSettings)
            }
            LaunchedEffect(Unit) { runCatching { play.requestFocus() } }
        }
    }
}

/** Réglages du lecteur : un panneau à droite, l'image reste visible. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SettingsPanel(settings: List<Setting>, modifier: Modifier = Modifier) {
    val first = remember { FocusRequester() }
    Column(
        modifier.fillMaxHeight().width(420.dp).background(Palette.ink900.copy(alpha = 0.96f))
            .verticalScroll(rememberScrollState()).padding(horizontal = 28.dp, vertical = 28.dp),
        verticalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        Text("Réglages", style = MaterialTheme.typography.headlineLarge)
        settings.forEachIndexed { si, s -> key(s.title) {
            // Le choix en cours du premier réglage reçoit la télécommande, à l'ouverture seulement.
            val start = remember { s.choices.indexOfFirst { it.selected }.coerceAtLeast(0) }
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(s.title, style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
                    s.hint?.let { Text(it, style = MaterialTheme.typography.labelMedium, color = Palette.muted) }
                }
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    s.choices.forEachIndexed { ci, c ->
                        PillButton(
                            c.label,
                            onClick = c.onClick,
                            selected = c.selected,
                            compact = true,
                            modifier = if (si == 0 && ci == start) Modifier.focusRequester(first) else Modifier,
                        )
                    }
                }
            }
        } }
    }
    LaunchedEffect(Unit) { runCatching { first.requestFocus() } }
}
