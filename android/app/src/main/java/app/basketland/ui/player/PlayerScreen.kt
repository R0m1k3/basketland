package app.basketland.ui.player

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.tv.material3.Button
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.data.Api
import app.basketland.data.ApiResult
import app.basketland.data.MatchDto
import app.basketland.data.Qualities
import app.basketland.data.ResumeStore
import app.basketland.player.ExoPlayback
import app.basketland.player.PlayerSession
import app.basketland.player.TvPlayerView
import app.basketland.player.planFor
import app.basketland.ui.PlayerArgs
import app.basketland.ui.common.LoadState

private data class Prepared(val match: MatchDto, val qualities: Qualities?)

/** Lecteur plein écran, destination de la navigation : Retour ramène à la fiche, rien ne reste en arrière-plan. */
@Composable
fun PlayerScreen(args: PlayerArgs, api: Api, resume: ResumeStore, onExit: () -> Unit) {
    var attempt by remember { mutableStateOf(0) }
    var state by remember { mutableStateOf<ApiResult<Prepared>?>(null) }
    LaunchedEffect(attempt) {
        state = null
        state = when (val r = api.match(args.id)) {
            is ApiResult.Ok -> {
                val m = r.value.match
                val q = if (m.video.kind == "mp4" && m.video.okId != null) (api.qualities(m.video.okId) as? ApiResult.Ok)?.value else null
                if (!r.value.hasVideo) ApiResult.Failed("Pas de vidéo pour ce match") else ApiResult.Ok(Prepared(m, q))
            }
            is ApiResult.Failed -> r
            ApiResult.Unauthorized -> ApiResult.Unauthorized
        }
    }
    Box(Modifier.fillMaxSize().background(Color.Black)) {
        LoadState(state, onRetry = { attempt++ }) { p -> PlayerContent(args, p, api, resume, onExit) }
    }
}

@Composable
private fun PlayerContent(args: PlayerArgs, p: Prepared, api: Api, resume: ResumeStore, onExit: () -> Unit) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    var error by remember { mutableStateOf<String?>(null) }
    var menu by remember { mutableStateOf(false) }
    var quality by remember { mutableStateOf(p.qualities?.default) }
    val exit = remember {
        var done = false
        { if (!done) { done = true; onExit() } }
    }
    val holder = remember {
        object {
            lateinit var session: PlayerSession
            val playback = ExoPlayback(ctx, api.http, onError = { error = it }, onEnded = { session.ended(); exit() })
        }
    }
    val session = remember {
        PlayerSession(
            holder.playback, { id, t -> api.watching(id, t) }, resume, args.id, p.match.video.duration?.toLong(), scope,
        ).also { holder.session = it }
    }
    fun plan() = planFor(p.match, args.version, quality, p.qualities?.default, api::absolute)
    var view by remember { mutableStateOf<TvPlayerView?>(null) }

    LaunchedEffect(Unit) { session.start(plan(), args.startSec) }
    DisposableEffect(Unit) { onDispose { session.stop() } }
    val owner = LocalLifecycleOwner.current
    DisposableEffect(owner) {
        // Bouton Accueil ou appli masquée : on arrête vraiment (pas de son en arrière-plan) et on revient à la fiche.
        val obs = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_STOP) { session.stop(); exit() } }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }

    Box(Modifier.fillMaxSize()) {
        AndroidView(
            modifier = Modifier.fillMaxSize(),
            factory = { c ->
                TvPlayerView(
                    c,
                    seekBy = session::seekBy,
                    togglePlay = holder.playback::togglePlay,
                    onBack = exit,
                    onMenu = { if (!p.qualities?.qualities.isNullOrEmpty()) menu = true },
                ).apply {
                    player = holder.playback.player
                    view = this
                    post { requestFocus() }
                }
            },
        )

        if (menu) {
            val first = remember { FocusRequester() }
            BackHandler { menu = false; view?.requestFocus() }
            Column(
                Modifier.align(Alignment.CenterEnd).padding(32.dp).background(MaterialTheme.colorScheme.surface, RoundedCornerShape(12.dp)).padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text("Qualité", style = MaterialTheme.typography.titleMedium)
                p.qualities?.qualities.orEmpty().forEachIndexed { i, q ->
                    Button(
                        onClick = {
                            quality = q.name
                            session.restartWith(plan())
                            menu = false
                            view?.requestFocus()
                        },
                        modifier = if (i == 0) Modifier.focusRequester(first) else Modifier,
                    ) { Text((if (q.name == quality) "✓ " else "") + (q.height?.let { "${it}p" } ?: q.name)) }
                }
            }
            LaunchedEffect(Unit) { runCatching { first.requestFocus() } }
        }

        error?.let { msg ->
            val f = remember { FocusRequester() }
            Column(
                Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.8f)),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                Text(msg, style = MaterialTheme.typography.titleLarge, color = Color.White)
                Spacer(Modifier.height(24.dp))
                Button(onClick = exit, modifier = Modifier.focusRequester(f)) { Text("Retour") }
            }
            LaunchedEffect(msg) { runCatching { f.requestFocus() } }
        }
    }
}
