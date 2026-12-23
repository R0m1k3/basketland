package app.basketland.player

import android.content.Context
import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.session.MediaSession
import app.basketland.DubController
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
    val player: ExoPlayer = ExoPlayer.Builder(ctx)
        .setMediaSourceFactory(DefaultMediaSourceFactory(http))
        .setSeekBackIncrementMs(10_000)
        .setSeekForwardIncrementMs(10_000)
        // Focus audio : une autre appli ou Alexa qui parle met la lecture en pause ou la baisse.
        .setAudioAttributes(
            AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MOVIE).build(),
            true,
        )
        .build()
    // Session média : touches média de la télécommande et commandes vocales (« Alexa, pause »).
    private val session: MediaSession = MediaSession.Builder(ctx, player).build()
    private var dub: DubController? = null
    private var dubUrl: String? = null
    private var released = false

    init {
        player.trackSelectionParameters = player.trackSelectionParameters.buildUpon().setPreferredTextLanguage("fr").build()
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
        if (plan.dubManifestUrl != null && dub == null) {
            dubUrl = plan.dubManifestUrl
            dub = DubController(player, DubController.buildAudioPlayer(ctx, http), plan.dubManifestUrl, client)
        }
    }

    override fun seekTo(sec: Long) {
        if (!released) player.seekTo(sec * 1000)
    }

    fun togglePlay() {
        if (released) return
        if (player.isPlaying) player.pause() else player.play()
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
