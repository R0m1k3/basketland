package app.basketland

import android.os.Build
import android.webkit.JavascriptInterface
import org.json.JSONObject

/**
 * Pont `window.BasketLandApp` exposé au site (voir `src/lib/appBridge.ts`).
 *
 * Seul le site BasketLand est chargé dans le WebView (tout autre lien part dans le
 * navigateur), et chaque méthode vérifie que la page affichée est bien celle de l'origine
 * configurée ([MainActivity.pageTrusted]) : aucune réponse sinon. Les sous-cadres d'une
 * autre origine sont de toute façon interdits par la CSP du site (`frame-src` = `self`).
 */
class WebBridge(private val activity: MainActivity, private val media: MediaController) {

    @JavascriptInterface
    fun isTv(): Boolean = activity.pageTrusted && activity.isTv

    @JavascriptInterface
    fun version(): String = if (activity.pageTrusted) BuildConfig.VERSION_NAME else ""

    /** Nom montré lors de la validation du code de connexion. */
    @JavascriptInterface
    fun deviceName(): String {
        if (!activity.pageTrusted) return ""
        val pm = activity.packageManager
        // Les modèles Fire TV ont des noms opaques (AFTGAZL…) : nom commercial.
        if (pm.hasSystemFeature("amazon.hardware.fire_tv")) return "Fire TV"
        val maker = Build.MANUFACTURER.replaceFirstChar { it.uppercase() }
        val model = Build.MODEL
        return if (model.startsWith(maker, ignoreCase = true)) model else "$maker $model"
    }

    /**
     * État du lecteur : `{"playing":true,"title":"…","subtitle":"…","position":12.3,"duration":7200}`
     * (secondes). Appelé à chaque lecture/pause/saut et toutes les quelques secondes.
     */
    @JavascriptInterface
    fun mediaState(json: String) {
        if (!activity.pageTrusted) return
        val o = try {
            JSONObject(json)
        } catch (_: Exception) {
            return
        }
        val playing = o.optBoolean("playing")
        activity.setKeepScreenOn(playing)
        media.update(
            playing = playing,
            title = o.optString("title").take(200),
            subtitle = o.optString("subtitle").take(200),
            positionSec = o.optDouble("position", 0.0),
            durationSec = o.optDouble("duration", 0.0),
        )
    }

    /** Lecteur natif disponible (TV) : le site lui confie la lecture. */
    @JavascriptInterface
    fun hasNativePlayer(): Boolean = activity.pageTrusted && activity.isTv

    /**
     * Lecture dans le lecteur natif : `{"url":"https://…/master.m3u8","kind":"hls","position":12.3,
     * "vtt":"WEBVTT…","subScale":1,"dub":"https://…/api/matches/12/dub"}` (`dub` facultatif : VF doublée). La position de sortie revient par `window.__blNativeEnded`.
     */
    @JavascriptInterface
    fun playNative(json: String) {
        if (!activity.pageTrusted) return
        val o = try {
            JSONObject(json)
        } catch (_: Exception) {
            return
        }
        activity.playNative(
            url = o.optString("url"),
            kind = o.optString("kind", "hls"),
            position = o.optDouble("position", 0.0),
            vtt = o.optString("vtt").takeIf { it.startsWith("WEBVTT") },
            subScale = o.optDouble("subScale", 1.0).toFloat(),
            dub = o.optString("dub").takeIf { it.isNotBlank() },
        )
    }

    /** Le lecteur a disparu (page quittée) : plus de session média. */
    @JavascriptInterface
    fun mediaClear() {
        if (!activity.pageTrusted) return
        activity.setKeepScreenOn(false)
        media.clear()
    }
}
