package app.basketland.ui.player

import android.os.SystemClock
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.data.Api
import app.basketland.data.ApiResult
import app.basketland.data.DubStatus
import app.basketland.data.MatchDto
import app.basketland.data.PlayerPrefs
import app.basketland.data.Qualities
import app.basketland.data.ResumeStore
import app.basketland.data.SubSize
import app.basketland.player.ExoPlayback
import app.basketland.player.PlayerSession
import app.basketland.player.SeekBuffer
import app.basketland.player.SoundMode
import app.basketland.player.TvPlayerView
import app.basketland.player.componentActivity
import app.basketland.player.onAppBackground
import app.basketland.player.planFor
import app.basketland.ui.PlayerArgs
import app.basketland.ui.Version
import app.basketland.ui.common.LoadState
import app.basketland.ui.common.PillButton
import app.basketland.ui.common.Spinner
import app.basketland.ui.match.versions
import app.basketland.ui.theme.Icons
import app.basketland.ui.theme.teamStyle
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlin.math.roundToInt

private data class Prepared(val match: MatchDto, val qualities: Qualities?, val versions: List<Version>)

private const val HIDE_MS = 5_000L
private const val TICK_MS = 200L
private val SPEEDS = listOf(1f, 1.25f, 1.5f, 2f)

private fun Version.label() = when (this) {
    Version.VO -> "VO"
    Version.VF_SUBS -> "VF sous-titrée"
    Version.VF_DUB -> "VF doublée"
}

private fun fr(v: Number) = v.toString().removeSuffix(".0").replace('.', ',')

/** Lecteur plein écran, destination de la navigation : Retour ramène à la fiche, rien ne reste en arrière-plan. */
@Composable
fun PlayerScreen(args: PlayerArgs, api: Api, resume: ResumeStore, prefs: PlayerPrefs, onExit: () -> Unit) {
    var attempt by remember { mutableStateOf(0) }
    var state by remember { mutableStateOf<ApiResult<Prepared>?>(null) }
    LaunchedEffect(attempt) {
        state = null
        state = when (val r = api.match(args.id)) {
            is ApiResult.Ok -> if (!r.value.hasVideo) ApiResult.Failed("Pas de vidéo pour ce match") else coroutineScope {
                val m = r.value.match
                // Une panne ici retire un choix du menu, jamais la lecture.
                val q = async { if (m.video.kind == "mp4" && m.video.okId != null) (api.qualities(m.video.okId) as? ApiResult.Ok)?.value else null }
                val subs = async { (api.subtitlesStatus(args.id) as? ApiResult.Ok)?.value ?: "none" }
                val dub = async { (api.dubStatus(args.id) as? ApiResult.Ok)?.value ?: DubStatus() }
                val ready = versions(true, subs.await(), dub.await().status, null).filter { it.playable }.map { it.version }
                ApiResult.Ok(Prepared(m, q.await(), (ready + args.version).distinct().sorted()))
            }
            is ApiResult.Failed -> r
            ApiResult.Unauthorized -> ApiResult.Unauthorized
        }
    }
    Box(Modifier.fillMaxSize().background(Color.Black)) {
        LoadState(state, onRetry = { attempt++ }) { p -> PlayerContent(args, p, api, resume, prefs, onExit) }
    }
}

@Composable
private fun PlayerContent(args: PlayerArgs, p: Prepared, api: Api, resume: ResumeStore, prefs: PlayerPrefs, onExit: () -> Unit) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    var error by remember { mutableStateOf<String?>(null) }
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
    val playback = holder.playback
    val session = remember {
        PlayerSession(
            playback, { id, t -> api.watching(id, t) }, resume, args.id, p.match.video.duration?.toLong(), scope,
        ).also { holder.session = it }
    }

    // Réglages en cours (gardés d'un match à l'autre, sauf la vitesse).
    var version by remember { mutableStateOf(args.version) }
    var wanted by remember { mutableStateOf(prefs.quality) }
    var subDelay by remember { mutableStateOf(prefs.subDelay) }
    var subSize by remember { mutableStateOf(prefs.subSize) }
    var subTop by remember { mutableStateOf(prefs.subTop) }
    var room by remember { mutableStateOf(prefs.room) }
    var sound by remember { mutableStateOf(prefs.sound) }
    var speed by remember { mutableStateOf(1f) }

    val mp4 = p.qualities?.qualities.orEmpty()
    fun mp4Name(): String? = mp4.firstOrNull { it.height != null && it.height == wanted }?.name ?: p.qualities?.default
    fun plan() = planFor(p.match, version, mp4Name(), p.qualities?.default, subDelay, api::absolute)

    var view by remember { mutableStateOf<TvPlayerView?>(null) }
    LaunchedEffect(view, subSize, subTop) { view?.styleSubtitles(subSize.scale, subTop) }

    LaunchedEffect(Unit) {
        playback.setHeight(wanted)
        playback.room = room
        playback.sound = sound
        session.start(plan(), args.startSec)
    }
    DisposableEffect(Unit) { onDispose { session.stop() } }
    val activity = remember(ctx) { ctx.componentActivity() }
    DisposableEffect(activity) {
        // Bouton Accueil ou appli masquée : on arrête vraiment (pas de son en arrière-plan) et on revient à la fiche.
        val remove = activity?.let { a -> onAppBackground(a.lifecycle) { session.stop(); exit() } }
        onDispose { remove?.invoke() }
    }

    // ------------------------------------------------------------ affichage et télécommande

    var panel by remember { mutableStateOf(Panel.NONE) }
    var touched by remember { mutableLongStateOf(0L) }
    val seeks = remember { SeekBuffer() }
    val duration = p.match.video.duration?.toLong()
    fun time(): PlayerTime {
        val pending = seeks.pending
        return PlayerTime(pending ?: playback.positionSec, playback.bufferedSec, playback.durationSec ?: duration, pending != null)
    }
    var now by remember { mutableStateOf(time()) }
    var playing by remember { mutableStateOf(true) }
    var height by remember { mutableStateOf<Int?>(null) }
    var heights by remember { mutableStateOf<List<Int>>(emptyList()) }
    var waiting by remember { mutableStateOf(true) }
    val root = remember { FocusRequester() }

    fun show(next: Panel) {
        touched = SystemClock.elapsedRealtime()
        panel = next
    }
    fun seek(dir: Int, repeat: Int) {
        seeks.add(dir * SeekBuffer.step(repeat), playback.positionSec, playback.durationSec ?: duration, SystemClock.elapsedRealtime())
        now = time()
        show(if (panel == Panel.NONE) Panel.TIMELINE else panel)
    }

    LaunchedEffect(Unit) {
        while (true) {
            val t = SystemClock.elapsedRealtime()
            seeks.due(t)?.let(session::seekTo)
            waiting = playback.waiting
            // Vide pendant un rechargement : la liste déjà connue reste affichée.
            playback.heights().takeIf { it.isNotEmpty() && it != heights }?.let { h ->
                heights = h
                // Qualité préférée absente de cette vidéo : Auto.
                playback.setHeight(wanted?.takeIf { it in h })
            }
            if (panel != Panel.NONE) {
                now = time()
                playing = playback.player.playWhenReady
                height = playback.height
                // En pause ou dans les réglages, rien ne disparaît tout seul.
                val stays = panel == Panel.SETTINGS || (panel == Panel.CONTROLS && !playing)
                val limit = if (panel == Panel.TIMELINE) 1_500L else HIDE_MS
                if (!stays && t - touched > limit) panel = Panel.NONE
            }
            delay(TICK_MS)
        }
    }
    // Sans commandes à l'écran, la télécommande revient à l'image.
    LaunchedEffect(panel, error) {
        if (error == null && (panel == Panel.NONE || panel == Panel.TIMELINE)) runCatching { root.requestFocus() }
    }

    BackHandler {
        when (panel) {
            Panel.SETTINGS -> show(Panel.CONTROLS)
            Panel.CONTROLS, Panel.TIMELINE -> panel = Panel.NONE
            Panel.NONE -> exit()
        }
    }

    fun onKey(e: KeyEvent): Boolean {
        val down = e.type == KeyEventType.KeyDown
        touched = SystemClock.elapsedRealtime()
        when (e.key) {
            Key.MediaPlayPause -> { if (down) { playback.togglePlay(); show(Panel.CONTROLS) }; return true }
            Key.MediaPlay -> { if (down) playback.setPlaying(true); return true }
            Key.MediaPause -> { if (down) { playback.setPlaying(false); show(Panel.CONTROLS) }; return true }
            Key.MediaRewind -> { if (down) seek(-1, e.nativeKeyEvent.repeatCount); return true }
            Key.MediaFastForward -> { if (down) seek(1, e.nativeKeyEvent.repeatCount); return true }
            Key.Menu -> { if (!down) show(if (panel == Panel.SETTINGS) Panel.CONTROLS else Panel.SETTINGS); return true }
        }
        if (error != null || panel == Panel.CONTROLS || panel == Panel.SETTINGS) return false
        when (e.key) {
            Key.DirectionLeft, Key.DirectionRight ->
                if (down) seek(if (e.key == Key.DirectionLeft) -1 else 1, e.nativeKeyEvent.repeatCount)
            Key.DirectionCenter, Key.Enter, Key.NumPadEnter ->
                if (!down) { playback.togglePlay(); playing = playback.player.playWhenReady; show(Panel.CONTROLS) }
            Key.DirectionUp, Key.DirectionDown -> if (!down) show(Panel.CONTROLS)
            else -> return false
        }
        return true
    }

    fun settings(): List<Setting> = buildList {
        if (p.versions.size > 1) {
            add(Setting("Version", choices = p.versions.map { v ->
                Choice(v.label(), v == version) { version = v; prefs.version = v; session.restartWith(plan()) }
            }))
        }
        if (version == Version.VF_DUB) {
            add(Setting("Son de la salle", "Sous la voix française", PlayerPrefs.ROOMS.map { r ->
                Choice("${(r * 100).roundToInt()} %", r == room) { room = r; prefs.room = r; playback.room = r }
            }))
        }
        if (mp4.isNotEmpty()) {
            val current = mp4Name()
            add(Setting("Qualité", choices = mp4.filter { (it.height ?: 0) >= 360 }.map { q ->
                Choice(q.height?.let { "${it}p" } ?: q.name, q.name == current) { wanted = q.height; prefs.quality = q.height; session.restartWith(plan()) }
            }))
        } else if (heights.isNotEmpty()) {
            fun pick(h: Int?) { wanted = h; prefs.quality = h; playback.setHeight(h) }
            val auto = wanted == null || wanted !in heights
            add(Setting("Qualité", height?.let { "Image actuelle : ${it}p" }, listOf(Choice("Auto", auto) { pick(null) }) +
                heights.filter { it >= 360 }.map { h -> Choice("${h}p", !auto && h == wanted) { pick(h) } }))
        }
        // Sans voix française, « Voix HD » revient à « Neutre ».
        val dubbed = version == Version.VF_DUB
        val heard = if (!dubbed && sound == SoundMode.HD_VOICE) SoundMode.NEUTRAL else sound
        add(Setting("Son", "Si les voix sonnent mal", SoundMode.entries.filter { dubbed || it != SoundMode.HD_VOICE }.map { m ->
            Choice(m.label, m == heard) { sound = m; prefs.sound = m; playback.sound = m }
        }))
        if (version == Version.VF_SUBS) {
            add(Setting("Taille des sous-titres", choices = SubSize.entries.map { s -> Choice(s.label, s == subSize) { subSize = s; prefs.subSize = s } }))
            add(Setting("Position des sous-titres", choices = listOf(
                Choice("En bas", !subTop) { subTop = false; prefs.subTop = false },
                Choice("En haut", subTop) { subTop = true; prefs.subTop = true },
            )))
            fun shift(v: Int) { prefs.subDelay = v; subDelay = prefs.subDelay; session.restartWith(plan()) }
            add(Setting("Décalage des sous-titres", (if (subDelay > 0) "+" else "") + fr(subDelay / 10.0) + " s", listOf(
                Choice("Plus tôt", false) { shift(subDelay - 5) },
                Choice("Plus tard", false) { shift(subDelay + 5) },
                Choice("Défaut", subDelay == PlayerPrefs.DEFAULT_SUB_DELAY) { shift(PlayerPrefs.DEFAULT_SUB_DELAY) },
            )))
        }
        add(Setting("Vitesse", if (version == Version.VF_DUB) "Voix française en ×1 seulement" else null, SPEEDS.map { s ->
            Choice(if (s == 1f) "Normale" else "×${fr(s)}", s == speed) { speed = s; playback.setSpeed(s) }
        }))
    }

    Box(Modifier.fillMaxSize().onPreviewKeyEvent(::onKey)) {
        AndroidView(
            modifier = Modifier.fillMaxSize().focusRequester(root).focusable(),
            factory = { c -> TvPlayerView(c).apply { player = playback.player; view = this } },
        )
        if (error == null && waiting) Spinner(Modifier.align(Alignment.Center))
        if (error == null && panel != Panel.NONE && panel != Panel.SETTINGS) {
            PlayerBar(
                title = "${teamStyle(p.match.away).nick} – ${teamStyle(p.match.home).nick}".uppercase(),
                status = listOfNotNull(height?.let { "${it}p" }, if (speed != 1f) "×${fr(speed)}" else null).joinToString(" · "),
                version = version.label(),
                time = now,
                playing = playing,
                full = panel == Panel.CONTROLS,
                onSeek = ::seek,
                onToggle = { playback.togglePlay(); playing = playback.player.playWhenReady },
                onVersion = if (p.versions.size > 1) ({ show(Panel.SETTINGS) }) else null,
                onSettings = { show(Panel.SETTINGS) },
                modifier = Modifier.align(Alignment.BottomCenter),
            )
        }
        if (error == null && panel == Panel.SETTINGS) SettingsPanel(settings(), Modifier.align(Alignment.CenterEnd))

        error?.let { msg ->
            val f = remember { FocusRequester() }
            Column(
                Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.85f)),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                Text(msg, style = MaterialTheme.typography.titleLarge)
                Spacer(Modifier.height(24.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                    PillButton("Réessayer", Icons.Play, { error = null; playback.retry() }, Modifier.focusRequester(f))
                    PillButton("Retour", onClick = exit)
                }
            }
            LaunchedEffect(msg) { runCatching { f.requestFocus() } }
        }
    }
}
