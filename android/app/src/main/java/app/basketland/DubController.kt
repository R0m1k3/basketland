package app.basketland

import android.os.Handler
import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.Executors

/**
 * VF doublée : voix française de synthèse jouée par un second ExoPlayer (audio seul) calé sur la
 * vidéo, avec la VO baissée à 20 % pendant la parole. Toute la décision est dans [DubSync] ;
 * ici, seulement la colle ExoPlayer / réseau / minuteries (fil principal).
 */
@OptIn(UnstableApi::class)
class DubController(
    private val video: ExoPlayer,
    private val audio: ExoPlayer,
    private val manifestBase: String,
    private val cookie: String?,
    private val userAgent: String?,
) {
    private val main = Handler(Looper.getMainLooper())
    private val net = Executors.newSingleThreadExecutor()
    private var manifest: DubManifest? = null
    private var merged: List<DoubleArray> = emptyList()
    private var loaded: List<DubChunk> = emptyList()
    private var released = false
    private var enabled = true
    private var fetching = false
    private var lastSeekAt = 0L

    private val videoListener = object : Player.Listener {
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
                lastSeekAt = System.currentTimeMillis()
                schedulePoll(DubSync.nextPollDelayMs(manifest, afterSeek = true))
            }
        }
    }

    private val tick = object : Runnable {
        private var n = 0
        override fun run() {
            if (released) return
            // Gain toutes les 50 ms (rampes de 150 ms) ; contrôle de dérive toutes les 250 ms.
            if (n++ % 5 == 0) sync() else applyGain()
            main.postDelayed(this, 50)
        }
    }

    private val poll = Runnable { fetch() }

    init {
        audio.setAudioAttributes(
            AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_SPEECH).build(),
            false,
        )
        audio.playWhenReady = false
        video.addListener(videoListener)
        fetch()
        main.post(tick)
    }

    /** VF doublée coupée / remise (le manifeste continue d'être suivi). */
    fun setEnabled(on: Boolean) {
        enabled = on
        sync()
    }

    val isEnabled: Boolean get() = enabled

    /** Vrai si une tranche couvre la position (la VF est audible ici). */
    val isActive: Boolean get() = loaded.isNotEmpty() && audio.playbackState != Player.STATE_IDLE

    fun release() {
        if (released) return
        released = true
        main.removeCallbacksAndMessages(null)
        video.removeListener(videoListener)
        video.volume = 1f
        net.shutdownNow()
        audio.release()
    }

    // ---------------------------------------------------------------- calage

    private fun videoSec() = video.currentPosition / 1000.0
    private fun videoPlaying() = video.playWhenReady && video.playbackState == Player.STATE_READY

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
                ),
            )
        }
        when (d) {
            is SyncDecision.Silent -> {
                if (audio.playbackState != Player.STATE_IDLE || loaded.isNotEmpty()) {
                    audio.stop()
                    audio.clearMediaItems()
                    loaded = emptyList()
                }
            }
            is SyncDecision.Load -> {
                loaded = d.chunks
                audio.setMediaItems(
                    d.chunks.map { MediaItem.Builder().setUri(it.url).setMediaId(it.idx.toString()).build() },
                    0,
                    (d.offsetSec * 1000).toLong(),
                )
                audio.playWhenReady = d.play
                audio.prepare()
            }
            is SyncDecision.Seek -> {
                audio.seekTo((d.offsetSec * 1000).toLong().coerceAtLeast(0))
                audio.playWhenReady = d.play
            }
            is SyncDecision.Steady -> {
                if (audio.playWhenReady != d.play) audio.playWhenReady = d.play
            }
        }
        applyGain()
    }

    /** VO à 20 % pendant la parole française (rampes de 150 ms), à plein sinon ou sans VF. */
    private fun applyGain() {
        val g = if (enabled && loaded.isNotEmpty() && audio.playbackState != Player.STATE_IDLE) {
            DubSync.duckGainAt(videoSec(), merged)
        } else {
            1f
        }
        if (video.volume != g) video.volume = g
    }

    // ---------------------------------------------------------------- manifeste

    private fun schedulePoll(delayMs: Long?) {
        main.removeCallbacks(poll)
        if (!released && delayMs != null) main.postDelayed(poll, delayMs)
    }

    private fun fetch() {
        if (released || fetching) return
        fetching = true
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
                    sync()
                }
                schedulePoll(DubSync.nextPollDelayMs(manifest, afterSeek = false))
            }
        }
    }

    private fun download(url: String): DubManifest? {
        val c = URL(url).openConnection() as HttpURLConnection
        try {
            c.connectTimeout = 10_000
            c.readTimeout = 15_000
            c.setRequestProperty("Accept", "application/json")
            cookie?.let { c.setRequestProperty("Cookie", it) }
            userAgent?.let { c.setRequestProperty("User-Agent", it) }
            if (c.responseCode != 200) return null
            return DubManifest.parse(c.inputStream.bufferedReader().readText(), manifestBase)
        } finally {
            c.disconnect()
        }
    }

    companion object {
        /** Second lecteur (audio seul) avec les mêmes en-têtes que le flux vidéo. */
        fun buildAudioPlayer(ctx: android.content.Context, http: DataSource.Factory): ExoPlayer =
            ExoPlayer.Builder(ctx).setMediaSourceFactory(DefaultMediaSourceFactory(http)).build()
    }
}
