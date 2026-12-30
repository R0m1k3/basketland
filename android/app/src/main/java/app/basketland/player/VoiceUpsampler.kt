package app.basketland.player

import android.content.Context
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor.AudioFormat
import androidx.media3.common.audio.BaseAudioProcessor
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink
import java.nio.ByteBuffer
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.roundToInt
import kotlin.math.sin

/**
 * Voix mono 24 kHz -> stéréo 48 kHz, le format de sortie de la TV : l'appareil n'a plus rien à
 * convertir. Un échantillon sur deux est celui d'origine, l'autre est interpolé (sinus cardinal
 * fenêtré). Tout autre format passe intact.
 */
@OptIn(UnstableApi::class)
class VoiceUpsampler : BaseAudioProcessor() {
    /** Derniers échantillons reçus, écrits deux fois pour être lus d'un seul tenant. */
    private val past = FloatArray(2 * TAPS)
    private var at = 0

    override fun onConfigure(inputAudioFormat: AudioFormat): AudioFormat =
        if (inputAudioFormat.sampleRate == 24_000 && inputAudioFormat.channelCount == 1 && inputAudioFormat.encoding == C.ENCODING_PCM_16BIT) {
            AudioFormat(48_000, 2, C.ENCODING_PCM_16BIT)
        } else {
            AudioFormat.NOT_SET
        }

    override fun queueInput(inputBuffer: ByteBuffer) {
        val out = replaceOutputBuffer(inputBuffer.remaining() * 4)
        while (inputBuffer.remaining() >= 2) {
            val v = inputBuffer.short.toFloat()
            past[at] = v
            past[at + TAPS] = v
            at = (at + 1) % TAPS
            // past[at] : le plus ancien des TAPS derniers échantillons.
            val same = past[at + TAPS / 2 - 1].toInt().toShort()
            var sum = 0f
            for (k in 0 until TAPS) sum += past[at + k] * COEFFS[k]
            val between = sum.roundToInt().coerceIn(-32_768, 32_767).toShort()
            out.putShort(same).putShort(same).putShort(between).putShort(between)
        }
        out.flip()
    }

    override fun onFlush() = clear()
    override fun onReset() = clear()

    private fun clear() {
        past.fill(0f)
        at = 0
    }

    companion object {
        private const val TAPS = 48

        private val COEFFS = FloatArray(TAPS).also { c ->
            val raw = DoubleArray(TAPS) { k ->
                val x = k - (TAPS - 1) / 2.0
                val w = 2 * PI * (k + 0.5) / TAPS
                sin(PI * x) / (PI * x) * (0.42 - 0.5 * cos(w) + 0.08 * cos(2 * w))
            }
            val total = raw.sum()
            for (k in 0 until TAPS) c[k] = (raw[k] / total).toFloat()
        }

        /** Sortie audio d'un lecteur dont la voix passe par ce convertisseur. */
        fun renderers(ctx: Context) = object : DefaultRenderersFactory(ctx) {
            override fun buildAudioSink(context: Context, enableFloatOutput: Boolean, enableAudioTrackPlaybackParams: Boolean): AudioSink =
                DefaultAudioSink.Builder(context).setAudioProcessors(arrayOf(VoiceUpsampler())).build()
        }.setMediaCodecSelector(SOFTWARE_AUDIO).setEnableDecoderFallback(true)
    }
}
