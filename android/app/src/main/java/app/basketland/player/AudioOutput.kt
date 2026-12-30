package app.basketland.player

import android.content.Context
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Handler
import androidx.annotation.OptIn
import androidx.media3.common.MimeTypes
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.Renderer
import androidx.media3.exoplayer.analytics.AnalyticsListener
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.mediacodec.MediaCodecSelector
import androidx.media3.exoplayer.video.VideoRendererEventListener

/**
 * Décodeur audio d'Android avant celui du fabricant, pour le secours. On trie sur `vendor` et pas
 * sur `softwareOnly` : jusqu'à Android 9 (Fire OS 7), Media3 déclare logiciels tous les décodeurs audio.
 */
@OptIn(UnstableApi::class)
fun androidDecoderFirst(all: MediaCodecSelector) = MediaCodecSelector { mime, secure, tunneling ->
    val found = all.getDecoderInfos(mime, secure, tunneling)
    if (MimeTypes.isAudio(mime)) found.sortedBy { it.vendor } else found
}

/**
 * Sorties d'un lecteur. Le son est décodé par l'appli (FFmpeg), comme le font les navigateurs sur
 * PC : celui de la Fire TV sonnait « compressé » en VO comme en VF, avec des fichiers identiques.
 * Il ne sert plus qu'en secours. L'image garde le décodeur matériel.
 */
@OptIn(UnstableApi::class)
open class TvRenderers(ctx: Context) : DefaultRenderersFactory(ctx) {
    init {
        setExtensionRendererMode(EXTENSION_RENDERER_MODE_PREFER)
        setMediaCodecSelector(androidDecoderFirst(MediaCodecSelector.DEFAULT))
        setEnableDecoderFallback(true)
    }

    override fun buildVideoRenderers(
        context: Context, extensionRendererMode: Int, mediaCodecSelector: MediaCodecSelector, enableDecoderFallback: Boolean,
        eventHandler: Handler, eventListener: VideoRendererEventListener, allowedVideoJoiningTimeMs: Long, out: ArrayList<Renderer>,
    ) = super.buildVideoRenderers(
        context, EXTENSION_RENDERER_MODE_OFF, mediaCodecSelector, enableDecoderFallback, eventHandler, eventListener, allowedVideoJoiningTimeMs, out,
    )
}

@OptIn(UnstableApi::class)
fun renderers(ctx: Context): DefaultRenderersFactory = TvRenderers(ctx)

/** Ce que la TV fait vraiment du son, affiché dans les réglages : à lire quand il sonne mal. */
@OptIn(UnstableApi::class)
class AudioReport(private val ctx: Context, player: ExoPlayer) : AnalyticsListener {
    private var decoder: String? = null
    private var output: AudioSink.AudioTrackConfig? = null

    init {
        player.addAnalyticsListener(this)
    }

    override fun onAudioDecoderInitialized(e: AnalyticsListener.EventTime, decoderName: String, initializedTimestampMs: Long, initializationDurationMs: Long) {
        decoder = decoderName
    }

    override fun onAudioTrackInitialized(e: AnalyticsListener.EventTime, config: AudioSink.AudioTrackConfig) {
        output = config
    }

    fun text(): String? = audioText(
        decoder,
        output?.sampleRate,
        ctx.getSystemService(AudioManager::class.java).getDevices(AudioManager.GET_DEVICES_OUTPUTS).map { it.type },
    )
}

/** « c2.android.aac.decoder · 48 kHz · HDMI », ou null avant le premier son. */
fun audioText(decoder: String?, sampleRate: Int?, devices: List<Int>): String? {
    if (decoder == null) return null
    val outputs = devices.map(::deviceName).distinct()
    return listOfNotNull(decoder, sampleRate?.let { "${it / 1000} kHz" }, outputs.joinToString(" + ").ifEmpty { null }).joinToString(" · ")
}

private fun deviceName(type: Int): String = when (type) {
    AudioDeviceInfo.TYPE_HDMI, AudioDeviceInfo.TYPE_HDMI_ARC, AudioDeviceInfo.TYPE_HDMI_EARC -> "HDMI"
    AudioDeviceInfo.TYPE_BLUETOOTH_A2DP -> "Bluetooth"
    AudioDeviceInfo.TYPE_BLUETOOTH_SCO -> "Bluetooth (mode appel)"
    AudioDeviceInfo.TYPE_BUILTIN_SPEAKER -> "haut-parleurs"
    AudioDeviceInfo.TYPE_LINE_DIGITAL -> "optique"
    else -> "sortie $type"
}
