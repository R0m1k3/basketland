package app.basketland.ui.update

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.unit.dp
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.ui.common.EDGE
import app.basketland.ui.common.PillButton
import app.basketland.ui.theme.Icons
import app.basketland.ui.theme.Palette
import app.basketland.update.UpdateState
import app.basketland.update.Updater

private class Page(val title: String, val body: String, val main: Pair<String, () -> Unit>?, val other: Pair<String, () -> Unit>? = null)

private fun mo(bytes: Long) = "%.1f Mo".format(java.util.Locale.FRENCH, bytes / 1_000_000.0)

/** Version installée, recherche et installation d'une nouvelle. [onClose] : retour à l'accueil. */
@Composable
fun UpdateScreen(up: Updater, onClose: () -> Unit) {
    val state by up.state.collectAsState()
    val later = "Plus tard" to { up.later(); onClose() }
    val page = when (val s = state) {
        UpdateState.Idle -> Page("BasketLand ${up.current}", "Les nouvelles versions sont publiées sur GitHub.", "Rechercher une mise à jour" to { up.check() })
        UpdateState.Checking -> Page("BasketLand ${up.current}", "Recherche en cours…", null)
        UpdateState.UpToDate -> Page("BasketLand est à jour", "Version installée : ${up.current}.", "Rechercher à nouveau" to { up.check() })
        is UpdateState.Available -> Page(
            "BasketLand ${s.release.version} est disponible",
            "Version installée : ${up.current}. Téléchargement de ${mo(s.release.size)}, sans perdre la connexion ni les reprises de lecture.",
            "Mettre à jour" to up::update, later,
        )
        is UpdateState.Downloading -> Page("Téléchargement de la version ${s.release.version}", "${s.percent} %", null)
        is UpdateState.Ready -> Page(
            "Version ${s.release.version} prête",
            "Confirmez l'installation dans la fenêtre de la Fire TV, puis rouvrez BasketLand.",
            "Installer" to up::installAgain, later,
        )
        is UpdateState.NeedsPermission -> Page(
            "Une autorisation est nécessaire",
            "La Fire TV doit autoriser BasketLand à installer sa mise à jour, une seule fois. Dans les paramètres : Ma Fire TV, " +
                "Options pour les développeurs, Installer des applis inconnues, BasketLand. Revenez ensuite ici.",
            "Ouvrir les paramètres" to up::openPermission, "Installer" to up::installAgain,
        )
        is UpdateState.Failed -> Page(
            "Mise à jour impossible", s.message,
            "Réessayer" to { if (s.release == null) up.check() else up.update() }, later,
        )
    }
    val focus = remember { FocusRequester() }
    Column(Modifier.fillMaxSize().padding(horizontal = EDGE * 2), verticalArrangement = Arrangement.Center) {
        Text(page.title, style = MaterialTheme.typography.displaySmall)
        Spacer(Modifier.height(12.dp))
        Text(page.body, Modifier.widthIn(max = 640.dp), Palette.dim, style = MaterialTheme.typography.titleSmall)
        (state as? UpdateState.Downloading)?.let { d ->
            Spacer(Modifier.height(20.dp))
            Box(Modifier.width(480.dp).height(8.dp).clip(CircleShape).background(Palette.ink700)) {
                Box(Modifier.fillMaxHeight().fillMaxWidth(d.percent / 100f).background(Palette.flame))
            }
        }
        if (page.main != null) {
            Spacer(Modifier.height(28.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                PillButton(page.main.first, if (state is UpdateState.Available) Icons.Download else null, page.main.second, Modifier.focusRequester(focus))
                page.other?.let { PillButton(it.first, onClick = it.second) }
            }
        }
    }
    // Les boutons changent avec l'état : la télécommande garde toujours une cible.
    LaunchedEffect(state::class) { runCatching { focus.requestFocus() } }
}
