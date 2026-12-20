package app.basketland.data

import android.content.SharedPreferences
import okhttp3.Cookie
import okhttp3.CookieJar
import okhttp3.HttpUrl

/**
 * Cookies du serveur gardés d'un lancement à l'autre (la session `bl_session` dure 30 jours et
 * se prolonge par `Set-Cookie`). Une entrée par nom : `cookie:<nom>` = texte du cookie.
 * Le cookie `bl_spoilers` n'est jamais renvoyé : l'appli affiche toujours les scores.
 */
class PersistentCookieJar(private val prefs: SharedPreferences) : CookieJar {

    override fun saveFromResponse(url: HttpUrl, cookies: List<Cookie>) {
        val e = prefs.edit()
        val now = System.currentTimeMillis()
        for (c in cookies) {
            if (c.expiresAt <= now) e.remove(KEY + c.name) else e.putString(KEY + c.name, c.toString())
        }
        e.apply()
    }

    override fun loadForRequest(url: HttpUrl): List<Cookie> {
        val now = System.currentTimeMillis()
        return stored(url).filter { it.name != SPOILERS && it.expiresAt > now && it.matches(url) }
    }

    /** Vrai s'il reste une session non expirée. */
    fun hasSession(): Boolean {
        val now = System.currentTimeMillis()
        return stored(null).any { it.name == SESSION && it.expiresAt > now }
    }

    fun clear() {
        val e = prefs.edit()
        prefs.all.keys.filter { it.startsWith(KEY) }.forEach { e.remove(it) }
        e.apply()
    }

    private fun stored(url: HttpUrl?): List<Cookie> {
        val parseUrl = url ?: PLACEHOLDER
        return prefs.all.entries.filter { it.key.startsWith(KEY) }
            .mapNotNull { (it.value as? String)?.let { v -> Cookie.parse(parseUrl, v) } }
    }

    private companion object {
        const val KEY = "cookie:"
        const val SESSION = "bl_session"
        const val SPOILERS = "bl_spoilers"
        val PLACEHOLDER: HttpUrl = HttpUrl.Builder().scheme("https").host("basketland.invalid").build()
    }
}
