package app.basketland.player

import android.content.Context
import android.media.AudioDeviceInfo
import android.media.AudioManager
import androidx.annotation.OptIn
import androidx.media3.common.MimeTypes
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.analytics.AnalyticsListener
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.mediacodec.MediaCodecSelector

/**
 * Décodeurs audio logiciels d'abord : celui d'Android rend le même son que celui d'un PC (vérifié
 * sur les flux ok.ru), alors que celui du fabricant peut y ajouter son traitement. L'image garde
 * le décodeur matériel.
 */
@OptIn(UnstableApi::class)
val SOFTWARE_AUDIO = MediaCodecSelector { mime, secure, tunneling ->
    val found = MediaCodecSelector.DEFAULT.getDecoderInfos(mime, secure, tunneling)
    if (MimeTypes.isAudio(mime)) found.sortedByDescending { it.softwareOnly } else found
}

/** Sorties d'un lecteur : [SOFTWARE_AUDIO], et le décodeur suivant si le premier ne démarre pas. */
@OptIn(UnstableApi::class)
fun renderers(ctx: Context): DefaultRenderersFactory = DefaultRenderersFactory(ctx).setMediaCodecSelector(SOFTWARE_AUDIO).setEnableDecoderFallback(true)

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
