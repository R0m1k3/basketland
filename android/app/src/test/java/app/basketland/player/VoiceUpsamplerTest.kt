package app.basketland.player

import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.AudioProcessor.AudioFormat
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.log10
import kotlin.math.sin

/** Voix 24 kHz mono -> 48 kHz stéréo : même son, sans le repli aigu d'une conversion grossière. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28])
class VoiceUpsamplerTest {
    private fun run(input: ShortArray, block: Int): ShortArray {
        val p = VoiceUpsampler()
        assertEquals(AudioFormat(48_000, 2, C.ENCODING_PCM_16BIT), p.configure(AudioFormat(24_000, 1, C.ENCODING_PCM_16BIT)))
        p.flush()
        val out = ArrayList<Short>()
        for (part in input.toList().chunked(block)) {
            val b = ByteBuffer.allocateDirect(part.size * 2).order(ByteOrder.nativeOrder())
            part.forEach(b::putShort); b.flip()
            p.queueInput(b)
            assertFalse("tout est consommé", b.hasRemaining())
            val o = p.output
            while (o.hasRemaining()) out += o.short
        }
        return out.toShortArray()
    }

    private fun sine(hz: Double, n: Int = 24_000) = ShortArray(n) { (16_000 * sin(2 * PI * hz * it / 24_000)).toInt().toShort() }

    /** Amplitude de [hz] dans la voie gauche, hors démarrage. */
    private fun level(x: ShortArray, hz: Double): Double {
        var re = 0.0; var im = 0.0; val from = 4_800; val n = 38_400
        for (i in from until from + n) { val v = x[2 * i].toDouble(); re += v * cos(2 * PI * hz * i / 48_000); im += v * sin(2 * PI * hz * i / 48_000) }
        return 2 * hypot(re, im) / n
    }

    @Test fun memeSonDansLesDeuxVoies() {
        val out = run(sine(1_000.0), 1_000)
        assertEquals(2 * 2 * 24_000, out.size)
        assertEquals(16_000.0, level(out, 1_000.0), 100.0)
        assertTrue((out.indices step 2).all { out[it] == out[it + 1] })
    }

    @Test fun pasDeRepliDansLesAigus() {
        for (hz in listOf(1_000.0, 5_000.0, 9_000.0)) {
            val out = run(sine(hz), 1_000)
            val db = 20 * log10(level(out, 24_000 - hz) / level(out, hz))
            assertTrue("$hz Hz : image à $db dB", db < -60)
        }
    }

    @Test fun decoupageSansEffet() = assertTrue(run(sine(3_000.0), 24_000).contentEquals(run(sine(3_000.0), 777)))

    @Test fun autresFormatsIntacts() {
        val p = VoiceUpsampler()
        assertEquals(AudioFormat.NOT_SET, p.configure(AudioFormat(48_000, 2, C.ENCODING_PCM_16BIT)))
        assertFalse(p.isActive)
    }
}
