package app.basketland

import java.net.URI

/**
 * Règles d'origine, sans dépendance Android (testées en JVM) :
 * - le pont JavaScript n'est offert qu'aux pages du site configuré ;
 * - l'APK d'une mise à jour n'est téléchargé que depuis l'hôte des Releases configuré.
 */
object TrustedUrls {
    private fun parse(url: String?): URI? =
        runCatching { URI(url ?: return null) }.getOrNull()?.takeIf { it.scheme == "https" && it.userInfo == null }

    private fun port(u: URI) = if (u.port == -1) 443 else u.port

    /** `url` est une page du site (HTTPS, même hôte, même port) ? */
    fun isSite(url: String?, siteUrl: String): Boolean {
        val u = parse(url) ?: return false
        val s = parse(siteUrl) ?: return false
        return u.host != null && u.host.equals(s.host, ignoreCase = true) && port(u) == port(s)
    }

    /** `apkUrl` est un fichier `.apk` en HTTPS sur l'hôte des Releases ? */
    fun isApk(apkUrl: String?, releasesApi: String): Boolean {
        val u = parse(apkUrl) ?: return false
        val api = parse(releasesApi) ?: return false
        return u.host != null && u.host.equals(api.host, ignoreCase = true) && port(u) == port(api) &&
            (u.path ?: "").endsWith(".apk")
    }
}
