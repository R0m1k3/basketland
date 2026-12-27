package app.basketland.player

import android.content.Context
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSource
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.RenderersFactory
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.exoplayer.trackselection.AdaptiveTrackSelection
import androidx.media3.exoplayer.trackselection.DefaultTrackSelector
import androidx.media3.exoplayer.upstream.DefaultBandwidthMeter
import androidx.media3.exoplayer.upstream.DefaultLoadErrorHandlingPolicy

/**
 * ExoPlayer réglé pour NOTRE serveur, comme hls.js sur le site (`HLS_CONFIG`). Avec les réglages
 * d'origine, l'appli partait en 240p puis changeait de qualité onze fois en 2 min 30, entre 30 et
 * 60 images/s : les segments déjà en cache arrivent très vite, les autres lentement, et
 * l'estimation du débit oscille.
 */
@OptIn(UnstableApi::class)
object VideoPlayerFactory {
    /** Plafond en Auto. Le 1080p reste accessible, choisi à la main. */
    const val AUTO_MAX_HEIGHT = 720

    /**
     * Plancher en Auto. Chez ok.ru, le son suit l'image : 264 kb/s en 720p, 133 en 480p, mais 68 en
     * 360p, 51 en 240p et 35 en 144p, où il devient métallique. Ces qualités restent au choix.
     */
    const val AUTO_MIN_HEIGHT = 480

    fun build(ctx: Context, http: DataSource.Factory, renderers: RenderersFactory = DefaultRenderersFactory(ctx)): ExoPlayer {
        // 90 s d'avance (bornées à 64 Mo : la mémoire d'une clé Fire TV), 20 s gardées en arrière.
        val load = DefaultLoadControl.Builder()
            .setBufferDurationsMs(90_000, 90_000, 2_500, 5_000)
            .setTargetBufferBytes(64 shl 20)
            .setPrioritizeTimeOverSizeThresholds(false)
            .setBackBuffer(20_000, true)
            .build()
        // Qualité : monter seulement avec 30 s d'avance, descendre seulement sous 10 s. Le 3e délai
        // (au-delà, l'avance en basse qualité est jetée pour être rechargée en mieux) dépasse le
        // tampon : rien n'est jamais jeté. À 25 s, sous le seuil de montée, les mêmes segments
        // étaient jetés puis rechargés sans fin, et la qualité ne remontait pas.
        val abr = AdaptiveTrackSelection.Factory(30_000, 10_000, 10 * 60_000, 0.9f)
        val tracks = DefaultTrackSelector(ctx, abr)
        tracks.setParameters(tracks.buildUponParameters().setMinVideoSize(0, AUTO_MIN_HEIGHT).setMaxVideoSize(Int.MAX_VALUE, AUTO_MAX_HEIGHT).setPreferredTextLanguage("fr"))
        val meter = DefaultBandwidthMeter.Builder(ctx).setInitialBitrateEstimate(8_000_000L).build()
        return ExoPlayer.Builder(ctx, renderers)
            .setLoadControl(load)
            .setTrackSelector(tracks)
            .setBandwidthMeter(meter)
            .setMediaSourceFactory(
                // Le serveur relance ok.ru lui-même : une nouvelle demande rejoint le téléchargement en cours.
                DefaultMediaSourceFactory(http).setLoadErrorHandlingPolicy(DefaultLoadErrorHandlingPolicy(8)),
            )
            .build()
    }
}
