package app.basketland.player

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Color
import androidx.annotation.OptIn
import androidx.core.content.res.ResourcesCompat
import androidx.media3.common.util.UnstableApi
import androidx.media3.ui.AspectRatioFrameLayout
import androidx.media3.ui.CaptionStyleCompat
import androidx.media3.ui.PlayerView
import androidx.media3.ui.SubtitleView
import app.basketland.R

/** Image et sous-titres seulement : les commandes sont dessinées par-dessus ([app.basketland.ui.player]). */
@SuppressLint("ViewConstructor")
@OptIn(UnstableApi::class)
class TvPlayerView(ctx: Context) : PlayerView(ctx) {
    init {
        setBackgroundColor(Color.BLACK)
        resizeMode = AspectRatioFrameLayout.RESIZE_MODE_FIT
        useController = false
        // Rond du système vu figé sur la Fire TV : l'appli dessine le sien (`Spinner`).
        setShowBuffering(SHOW_BUFFERING_NEVER)
        keepScreenOn = true
        // La télécommande parle aux commandes, jamais à la vue vidéo.
        isFocusable = false
        descendantFocusability = FOCUS_BLOCK_DESCENDANTS
    }

    /** VF lisible de loin : texte blanc sur fond sombre, à la taille et à la place choisies. */
    fun styleSubtitles(scale: Float, top: Boolean) {
        val sv = subtitleView ?: return
        val face = runCatching { ResourcesCompat.getFont(context, R.font.inter_semibold) }.getOrNull()
        sv.setStyle(CaptionStyleCompat(Color.WHITE, Color.argb(170, 0, 0, 0), Color.TRANSPARENT, CaptionStyleCompat.EDGE_TYPE_NONE, Color.BLACK, face))
        sv.setFractionalTextSize(SubtitleView.DEFAULT_TEXT_SIZE_FRACTION * scale)
        sv.setBottomPaddingFraction(if (top) 0.8f else 0.08f)
    }
}
