package app.basketland

import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.annotation.OptIn
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSource
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import java.util.concurrent.Executors
import kotlin.math.roundToLong
import app.basketland.player.SoundMode
import app.basketland.player.VoiceUpsampler
import okhttp3.OkHttpClient
import okhttp3.Request

/**
 * VF doublée : voix française de synthèse jouée par un second ExoPlayer (audio seul) calé sur la
 * vidéo, avec la VO maintenue à 30 % pendant la parole. Toute la décision est dans [DubSync] ;
 * ici, seulement la colle ExoPlayer / réseau / minuteries (fil principal).
 */
@OptIn(UnstableApi::class)
class DubController(
    private val video: ExoPlayer,
    private val audio: ExoPlayer,
    private val manifestBase: String,
    private val client: OkHttpClient,
    sound: SoundMode,
) {
    private val main = Handler(Looper.getMainLooper())
    private val net = Executors.newSingleThreadExecutor()
    private var manifest: DubManifest? = null
    private var merged: List<DoubleArray> = emptyList()
    private var loaded: List<DubChunk> = emptyList()
    private var released = false
    private var enabled = true
    private var fetching = false
    private var refreshPending = false
    private val retry = DubRetry()
    private val lead = DubLead()
    private var room = DubSync.DUCK_LEVEL
    private var userVolume = video.volume
    private var lastVideoVolume = userVolume

    private val audioListener = object : Player.Listener {
        override fun onIsPlayingChanged(isPlaying: Boolean) {
            if (!released) applyGain()
        }

        override fun onPlayerError(error: PlaybackException) {
            if (released) return
            loaded.getOrNull(audio.currentMediaItemIndex)?.let {
                retry.failed(it.url, SystemClock.elapsedRealtime())
            }
            mix(1f)
            // Une correction en cours peut avoir remplacé l'URL en erreur.
            refreshSoon()
        }
    }

    private val videoListener = object : Player.Listener {
        override fun onVolumeChanged(volume: Float) {
            if (!released && video.volume != lastVideoVolume) applyGain()
        }

        override fun onIsPlayingChanged(isPlaying: Boolean) = sync()
        override fun onPlaybackStateChanged(playbackState: Int) = sync()
        override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) = sync()
        override fun onPlaybackParametersChanged(playbackParameters: androidx.media3.common.PlaybackParameters) = sync()
        override fun onPositionDiscontinuity(
            oldPosition: Player.PositionInfo,
            newPosition: Player.PositionInfo,
            reason: Int,
        ) {
            if (reason == Player.DISCONTINUITY_REASON_SEEK || reason == Player.DISCONTINUITY_REASON_SEEK_ADJUSTMENT) {
                sync()
                // Nouvelle position : le manifeste repart vite (signe de vie + tranche peut-être prête).
                refreshSoon()
            }
        }
    }

    private val tick = object : Runnable {
        private var n = 0
        override fun run() {
            if (released) return
            // Gain toutes les 50 ms ; contrôle de dérive toutes les 250 ms.
            if (n++ % 5 == 0) sync() else applyGain()
            main.postDelayed(this, 50)
        }
    }

    private val poll = Runnable { fetch() }

    init {
        audio.setAudioAttributes(sound.voice, false)
        audio.playWhenReady = false
        audio.volume = userVolume
        audio.addListener(audioListener)
        video.addListener(videoListener)
        fetch()
        main.post(tick)
    }

    /** VF doublée coupée / remise (le manifeste continue d'être suivi). */
    fun setEnabled(on: Boolean) {
        if (on && !enabled) refreshSoon()
        enabled = on
        sync()
    }

    val isEnabled: Boolean get() = enabled

    /** Niveau du son d'origine sous la voix française (0 à 1). */
    fun setRoom(level: Float) {
        room = level.coerceIn(0f, 1f)
        if (!released) applyGain()
    }

    /** Vrai si une tranche couvre la position (la VF est audible ici). */
    val isActive: Boolean get() = audibleTime() != null

    fun release() {
        if (released) return
        released = true
        main.removeCallbacksAndMessages(null)
        video.removeListener(videoListener)
        audio.removeListener(audioListener)
        mix(1f)
        net.shutdownNow()
        audio.release()
    }

    // ---------------------------------------------------------------- calage

    private fun videoSec() = video.currentPosition / 1000.0
    private fun videoPlaying() = video.isPlaying

    private fun mediaItem(chunk: DubChunk): MediaItem {
        val item = MediaItem.Builder().setUri(chunk.url).setMediaId(chunk.idx.toString())
        if (chunk.start != chunk.fileStart || chunk.end != chunk.fileEnd) {
            val trim = MediaItem.ClippingConfiguration.Builder()
            if (chunk.start > chunk.fileStart) {
                trim.setStartPositionMs(((chunk.start - chunk.fileStart) * 1000).roundToLong())
            }
            if (chunk.end < chunk.fileEnd) {
                trim.setEndPositionMs(((chunk.end - chunk.fileStart) * 1000).roundToLong())
            }
            item.setClippingConfiguration(trim.build())
        }
        return item.build()
    }

    private fun stopAudio() {
        if (audio.playbackState != Player.STATE_IDLE || loaded.isNotEmpty()) {
            audio.stop()
            audio.clearMediaItems()
            loaded = emptyList()
        }
    }

    private fun refreshPlaylist(chunks: List<DubChunk>) {
        val index = audio.currentMediaItemIndex
        val revised = DubSync.revisedPlaylist(loaded, index, chunks) ?: return
        if (revised.isEmpty()) {
            stopAudio()
        } else {
            // ExoPlayer continue la tranche courante pendant la mise à jour.
            val from = index + 1
            audio.replaceMediaItems(from, loaded.size, revised.drop(from).map(::mediaItem))
            loaded = revised
        }
    }

    private fun sync() {
        if (released) return
        val m = manifest
        val speed = video.playbackParameters.speed.toDouble()
        var audioIdx: Int? = null
        var audioSec: Double? = null
        val st = audio.playbackState
        if (loaded.isNotEmpty() && st != Player.STATE_IDLE && st != Player.STATE_ENDED) {
            val i = audio.currentMediaItemIndex
            loaded.getOrNull(i)?.let {
                audioIdx = it.idx
                audioSec = it.start + audio.currentPosition / 1000.0
            }
        }
        val d = if (!enabled || m == null) {
            SyncDecision.Silent
        } else {
            DubSync.decide(
                SyncInput(
                    videoSec = videoSec(),
                    videoPlaying = videoPlaying(),
                    speed = speed,
                    chunks = m.chunks,
                    audioChunkIdx = audioIdx,
                    audioSec = audioSec,
                    audioReady = st == Player.STATE_READY,
                    playlist = loaded,
                    settling = audioSec?.let { lead.settling(SystemClock.elapsedRealtime(), audio.isPlaying, videoSec() - it) } ?: false,
                ),
            )
        }
        when (d) {
            is SyncDecision.Silent -> stopAudio()
            is SyncDecision.Load -> {
                if (retry.blocked(d.chunks.first().url, SystemClock.elapsedRealtime())) {
                    stopAudio()
                    applyGain()
                    return
                }
                loaded = d.chunks
                audio.setMediaItems(
                    d.chunks.map(::mediaItem),
                    0,
                    (d.offsetSec * 1000).toLong(),
                )
                audio.playWhenReady = d.play
                audio.prepare()
            }
            is SyncDecision.Seek -> {
                val ahead = if (d.play) lead.seconds else 0.0
                audio.seekTo(((d.offsetSec + ahead) * 1000).toLong().coerceAtLeast(0))
                audio.playWhenReady = d.play
                if (d.play) lead.sought(SystemClock.elapsedRealtime())
            }
            is SyncDecision.Steady -> {
                if (audio.playWhenReady != d.play) audio.playWhenReady = d.play
            }
        }
        applyGain()
    }

    private fun audibleTime(): Double? {
        if (released || !enabled || loaded.isEmpty()) return null
        return DubSync.audibleAt(
            videoSec(), videoPlaying(), loaded.getOrNull(audio.currentMediaItemIndex),
            audio.currentPosition / 1000.0, audio.isPlaying,
        )
    }

    /** VO en retrait sous la VF et dans les pauses courtes. Retour immédiat sans VF. */
    private fun applyGain() {
        val g = audibleTime()?.let { DubSync.duckGainAt(it, merged, room) } ?: 1f
        mix(g)
    }

    /** Le volume choisi, y compris le mode muet, s'applique aussi au lecteur de la VF.
     * Une variation de la salle ne doit jamais devenir le nouveau réglage du spectateur. */
    private fun mix(gain: Float) {
        val current = video.volume
        if (current != lastVideoVolume) userVolume = current
        if (audio.volume != userVolume) audio.volume = userVolume
        lastVideoVolume = userVolume * gain
        if (current != lastVideoVolume) video.volume = lastVideoVolume
    }

    // ---------------------------------------------------------------- manifeste

    private fun refreshSoon() {
        if (fetching) refreshPending = true
        else schedulePoll(DubSync.nextPollDelayMs(manifest, afterSeek = true))
    }

    private fun schedulePoll(delayMs: Long?) {
        main.removeCallbacks(poll)
        if (!released && delayMs != null) main.postDelayed(poll, delayMs)
    }

    private fun fetch() {
        if (released || fetching) return
        fetching = true
        refreshPending = false
        val url = DubSync.manifestUrl(manifestBase, videoSec(), videoPlaying() && manifest?.ready != true)
        net.execute {
            val m = try {
                download(url)
            } catch (_: Exception) {
                null
            }
            main.post {
                fetching = false
                if (released) return@post
                if (m != null) {
                    manifest = m
                    merged = DubSync.mergeSpeech(m.chunks)
                    refreshPlaylist(m.chunks)
                    sync()
                }
                schedulePoll(DubSync.nextPollDelayMs(manifest, afterSeek = refreshPending))
            }
        }
    }

    private fun download(url: String): DubManifest? {
        // Même client que l'appli : cookie de session et User-Agent déjà posés.
        val req = Request.Builder().url(url).header("Accept", "application/json").build()
        client.newCall(req).execute().use { res ->
            if (res.code != 200) return null
            return DubManifest.parse(res.body?.string() ?: return null, manifestBase)
        }
    }

    companion object {
        /** Second lecteur (audio seul) avec les mêmes en-têtes que le flux vidéo. */
        fun buildAudioPlayer(ctx: android.content.Context, http: DataSource.Factory, sound: SoundMode): ExoPlayer =
            ExoPlayer.Builder(ctx, if (sound == SoundMode.HD_VOICE) VoiceUpsampler.renderers(ctx) else DefaultRenderersFactory(ctx))
                .setMediaSourceFactory(DefaultMediaSourceFactory(http)).build()
    }
}
