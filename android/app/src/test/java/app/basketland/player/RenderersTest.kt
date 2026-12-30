package app.basketland.player

import android.content.Context
import android.os.Handler
import android.os.Looper
import androidx.media3.common.C
import androidx.media3.common.MimeTypes
import androidx.media3.exoplayer.Renderer
import androidx.media3.exoplayer.RenderersFactory
import androidx.media3.exoplayer.audio.AudioRendererEventListener
import androidx.media3.exoplayer.mediacodec.MediaCodecInfo
import androidx.media3.exoplayer.mediacodec.MediaCodecSelector
import androidx.media3.exoplayer.video.VideoRendererEventListener
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28])
class RenderersTest {
    private val ctx = ApplicationProvider.getApplicationContext<Context>()

    private fun names(f: RenderersFactory, type: Int): List<String> = f.createRenderers(
        Handler(Looper.getMainLooper()), object : VideoRendererEventListener {}, object : AudioRendererEventListener {}, {}, {},
    ).filter { r: Renderer -> r.trackType == type }.map { it.name }

    /** Le son d'abord par le décodeur de l'appli ; celui de l'appareil reste en secours. */
    @Test
    fun sonDecodeParLAppli() {
        for (f in listOf(renderers(ctx), VoiceUpsampler.renderers(ctx))) {
            assertEquals(listOf("FfmpegAudioRenderer", "MediaCodecAudioRenderer"), names(f, C.TRACK_TYPE_AUDIO))
        }
    }

    /** L'image garde le décodeur matériel : jamais FFmpeg, trop lent sur une Fire TV. */
    @Test
    fun imageParLAppareil() {
        assertEquals(listOf("MediaCodecVideoRenderer"), names(renderers(ctx), C.TRACK_TYPE_VIDEO))
    }

    /**
     * Android 9 (Fire OS 7) : Media3 y déclare « logiciels » tous les décodeurs audio, celui du
     * fabricant compris. Le secours doit quand même être celui d'Android.
     */
    @Test
    fun secoursAndroidAvantFabricant() {
        fun codec(name: String, vendor: Boolean) = MediaCodecInfo.newInstance(
            name, MimeTypes.AUDIO_AAC, MimeTypes.AUDIO_AAC, null, false, /* softwareOnly= */ true, vendor, false, false,
        )
        val found = listOf(codec("OMX.dolby.aac.decoder", true), codec("OMX.google.aac.decoder", false))
        val sorted = androidDecoderFirst(MediaCodecSelector { _, _, _ -> found }).getDecoderInfos(MimeTypes.AUDIO_AAC, false, false)
        assertEquals("OMX.google.aac.decoder", sorted.first().name)
        assertTrue(sorted.size == 2)
    }
}
