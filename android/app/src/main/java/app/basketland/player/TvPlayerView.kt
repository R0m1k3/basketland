package app.basketland.player

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Color
import android.view.KeyEvent
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.ui.AspectRatioFrameLayout
import androidx.media3.ui.CaptionStyleCompat
import androidx.media3.ui.PlayerView
import androidx.media3.ui.SubtitleView

/**
 * Vue du lecteur pilotée à la télécommande. Barre masquée : gauche / droite = −10 / +10 s
 * (plus vite en restant appuyé), OK = lecture / pause, haut / bas = montrer la barre.
 * Retour : masque la barre si elle est visible, sinon [onBack]. Menu : [onMenu] (qualité).
 */
@SuppressLint("ViewConstructor")
@OptIn(UnstableApi::class)
class TvPlayerView(
    ctx: Context,
    private val seekBy: (Int) -> Unit,
    private val togglePlay: () -> Unit,
    private val onBack: () -> Unit,
    private val onMenu: () -> Unit,
) : PlayerView(ctx) {
    private var repeats = 0

    init {
        setBackgroundColor(Color.BLACK)
        resizeMode = AspectRatioFrameLayout.RESIZE_MODE_FIT
        setShowSubtitleButton(true)
        setShowNextButton(false)
        setShowPreviousButton(false)
        controllerShowTimeoutMs = 3500
        setShowBuffering(SHOW_BUFFERING_ALWAYS)
        keepScreenOn = true
        isFocusable = true
        isFocusableInTouchMode = true
        styleSubtitles(subtitleView)
    }

    private fun styleSubtitles(sv: SubtitleView?) {
        sv ?: return
        // VF lisible de loin : texte blanc sur fond sombre.
        sv.setStyle(CaptionStyleCompat(Color.WHITE, Color.argb(170, 0, 0, 0), Color.TRANSPARENT, CaptionStyleCompat.EDGE_TYPE_NONE, Color.BLACK, null))
        sv.setFractionalTextSize(SubtitleView.DEFAULT_TEXT_SIZE_FRACTION * 1.1f)
        sv.setApplyEmbeddedStyles(true)
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        val code = event.keyCode
        if (code == KeyEvent.KEYCODE_BACK) {
            if (event.action == KeyEvent.ACTION_UP && !event.isCanceled) {
                if (isControllerFullyVisible) hideController() else onBack()
            }
            return true
        }
        if (code == KeyEvent.KEYCODE_MENU) {
            if (event.action == KeyEvent.ACTION_UP) onMenu()
            return true
        }
        if (!isControllerFullyVisible) {
            when (code) {
                KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.KEYCODE_DPAD_RIGHT -> {
                    if (event.action == KeyEvent.ACTION_DOWN) {
                        repeats = if (event.repeatCount == 0) 0 else repeats + 1
                        val step = when {
                            repeats < 6 -> 10
                            repeats < 16 -> 30
                            else -> 60
                        }
                        seekBy(if (code == KeyEvent.KEYCODE_DPAD_LEFT) -step else step)
                    }
                    return true
                }
                KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> {
                    if (event.action == KeyEvent.ACTION_UP) {
                        togglePlay()
                        showController()
                    }
                    return true
                }
                KeyEvent.KEYCODE_DPAD_UP, KeyEvent.KEYCODE_DPAD_DOWN -> {
                    if (event.action == KeyEvent.ACTION_DOWN) showController()
                    return true
                }
            }
        }
        return super.dispatchKeyEvent(event)
    }
}
