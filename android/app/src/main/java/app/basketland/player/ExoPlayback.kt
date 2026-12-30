package app.basketland.player

import android.content.Context
import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.MediaSession
import app.basketland.DubController
import app.basketland.DubSync
import okhttp3.OkHttpClient

/**
 * Lecture réelle : ExoPlayer qui passe par le client OkHttp de l'appli (donc le cookie de
 * session), sous-titres VF WebVTT du serveur, et doublage par [DubController] (second lecteur
 * audio, VO baissée sous la voix française). Session média et focus audio comme une appli vidéo classique.
 */
@OptIn(UnstableApi::class)
class ExoPlayback(
    private val ctx: Context,
    private val client: OkHttpClient,
    private val onError: (String) -> Unit,
    private val onEnded: () -> Unit,
) : Playback {
    private val http = OkHttpDataSource.Factory(client)
    val player: ExoPlayer = VideoPlayerFactory.build(ctx, http).apply {
        // Focus audio : une autre appli ou Alexa qui parle met la lecture en pause ou la baisse.
        setAudioAttributes(SoundMode.HD_VOICE.match, true)
    }
    private val report = AudioReport(ctx, player)

    /** Décodeur, fréquence et sortie du son d'origine. */
    val audioText: String? get() = if (released) null else report.text()

    // Session média : touches média de la télécommande et commandes vocales (« Alexa, pause »).
    private val session: MediaSession = MediaSession.Builder(ctx, player).build()
    private var dub: DubController? = null
    private var dubUrl: String? = null
    private var released = false
    private var loadedUrl: String? = null
    private var loadedSubs: String? = null

    /** Niveau du son d'origine sous la voix française. */
    var room: Float = DubSync.DUCK_LEVEL
        set(v) {
            field = v
            dub?.setRoom(v)
        }

    /** Présentation du son à la TV. En cours de VF doublée, la voix repart avec un nouveau lecteur. */
    var sound: SoundMode = SoundMode.HD_VOICE
        set(v) {
            if (released || v == field) return
            field = v
            player.setAudioAttributes(v.match, true)
            if (dub != null) {
                dub?.release()
                dub = dubFor(dubUrl ?: return)
            }
        }

    private fun dubFor(url: String) =
        DubController(player, DubController.buildAudioPlayer(ctx, http, sound), url, client, sound).also { it.setRoom(room) }

    init {
        player.addListener(object : Player.Listener {
            override fun onPlayerError(error: PlaybackException) = onError("Lecture impossible (${error.errorCodeName})")
            override fun onPlaybackStateChanged(state: Int) {
                if (state == Player.STATE_ENDED) onEnded()
            }
        })
    }

    override val positionSec: Long get() = if (released) 0 else player.currentPosition / 1000
    override val isPlaying: Boolean get() = !released && player.isPlaying

    override fun start(plan: PlaybackPlan, startSec: Long) {
        if (released) return
        // Détacher l'ancien lecteur avant de changer de flux, y compris
        // lors d'un retour à la VO ou aux seuls sous-titres.
        if (plan.dubManifestUrl != dubUrl) {
            dub?.release()
            dub = null
            dubUrl = null
        }
        // Même flux (VO <-> VF doublée) : l'image continue, seule la voix change.
        val same = plan.url == loadedUrl && plan.subtitlesUrl == loadedSubs && player.playbackState != Player.STATE_IDLE
        if (!same) load(plan, startSec)
        if (plan.dubManifestUrl != null && dub == null) {
            dubUrl = plan.dubManifestUrl
            dub = dubFor(plan.dubManifestUrl)
        }
    }

    private fun load(plan: PlaybackPlan, startSec: Long) {
        loadedUrl = plan.url
        loadedSubs = plan.subtitlesUrl
        val item = MediaItem.Builder().setUri(plan.url).setMimeType(
            if (plan.mime == MIME_MP4) MimeTypes.VIDEO_MP4 else MimeTypes.APPLICATION_M3U8,
        )
        plan.subtitlesUrl?.let { vtt ->
            item.setSubtitleConfigurations(
                listOf(
                    MediaItem.SubtitleConfiguration.Builder(Uri.parse(vtt))
                        .setMimeType(MimeTypes.TEXT_VTT)
                        .setLanguage("fr")
                        .setLabel("VF")
                        .setSelectionFlags(C.SELECTION_FLAG_DEFAULT)
                        .build(),
                ),
            )
        }
        player.setMediaItem(item.build(), startSec * 1000)
        player.playWhenReady = true
        player.prepare()
    }

    /** Après une erreur : reprend au même endroit. */
    fun retry() {
        if (released) return
        player.prepare()
        player.play()
    }

    /** Durée (s), null tant qu'elle est inconnue. */
    val durationSec: Long? get() = if (released) null else player.duration.takeIf { it != C.TIME_UNSET && it > 0 }?.div(1000)
    val bufferedSec: Long get() = if (released) 0 else player.bufferedPosition / 1000

    /** Hauteurs d'image du flux HLS, de la plus grande à la plus petite (vide pour un MP4). */
    fun heights(): List<Int> {
        if (released) return emptyList()
        return player.currentTracks.groups.filter { it.type == C.TRACK_TYPE_VIDEO }
            .flatMap { g -> (0 until g.length).map { g.getTrackFormat(it).height } }
            .filter { it > 0 }.distinct().sortedDescending()
    }

    /** Hauteur de l'image affichée. */
    val height: Int? get() = if (released) null else player.videoSize.height.takeIf { it > 0 }

    /** Qualité HLS : une hauteur fixe, ou null pour Auto (de 480p à 720p). */
    fun setHeight(h: Int?) {
        if (released) return
        player.trackSelectionParameters = player.trackSelectionParameters.buildUpon()
            .setMinVideoSize(0, h ?: VideoPlayerFactory.AUTO_MIN_HEIGHT)
            .setMaxVideoSize(Int.MAX_VALUE, h ?: VideoPlayerFactory.AUTO_MAX_HEIGHT)
            .build()
    }

    /** L'image attend des données (départ, saut, réseau trop lent). */
    val waiting: Boolean get() = !released && player.playbackState == Player.STATE_BUFFERING

    fun setSpeed(speed: Float) {
        if (!released) player.setPlaybackSpeed(speed)
    }

    fun setPlaying(on: Boolean) {
        if (!released) player.playWhenReady = on
    }

    override fun seekTo(sec: Long) {
        if (!released) player.seekTo(sec * 1000)
    }

    fun togglePlay() {
        if (released) return
        // playWhenReady et non isPlaying : la pause doit marcher aussi pendant une mise en tampon.
        player.playWhenReady = !player.playWhenReady
    }

    override fun release() {
        if (released) return
        released = true
        dub?.release()
        dub = null
        session.release()
        player.release()
    }

    override fun onPlayingChanged(cb: (Boolean) -> Unit) {
        player.addListener(object : Player.Listener {
            override fun onIsPlayingChanged(isPlaying: Boolean) = cb(isPlaying)
        })
    }
}
