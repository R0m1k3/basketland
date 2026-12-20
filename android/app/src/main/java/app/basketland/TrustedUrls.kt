package app.basketland

import java.net.URI

/**
 * Règle d'origine, sans dépendance Android (testée en JVM) : l'APK d'une mise à jour n'est
 * téléchargé que depuis l'hôte des Releases configuré. GitHub sert son API sur
 * `api.github.com` et les fichiers des Releases sur `github.com` : cet hôte-là est attendu.
 */
object TrustedUrls {
    private fun parse(url: String?): URI? =
        runCatching { URI(url ?: return null) }.getOrNull()?.takeIf { it.scheme == "https" && it.userInfo == null }

    private fun port(u: URI) = if (u.port == -1) 443 else u.port

    private fun downloadHost(api: URI): String? =
        if (api.host.equals("api.github.com", ignoreCase = true)) "github.com" else api.host

    /** `apkUrl` est un fichier `.apk` en HTTPS sur l'hôte des Releases ? */
    fun isApk(apkUrl: String?, releasesApi: String): Boolean {
        val u = parse(apkUrl) ?: return false
        val api = parse(releasesApi) ?: return false
        return u.host != null && u.host.equals(downloadHost(api), ignoreCase = true) && port(u) == port(api) &&
            (u.path ?: "").endsWith(".apk")
    }
}
