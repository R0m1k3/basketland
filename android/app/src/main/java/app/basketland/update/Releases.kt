package app.basketland.update

import app.basketland.TrustedUrls
import app.basketland.data.ApiJson
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.builtins.ListSerializer

/** Version publiée sur GitHub. [sha256] : empreinte donnée par GitHub, absente des vieilles Releases. */
data class Release(val version: String, val apkUrl: String, val size: Long, val sha256: String?)

@Serializable
private data class GhAsset(
    val name: String = "",
    val size: Long = 0,
    val digest: String? = null,
    @SerialName("browser_download_url") val url: String = "",
)

@Serializable
private data class GhRelease(
    @SerialName("tag_name") val tag: String = "",
    val draft: Boolean = false,
    val prerelease: Boolean = false,
    val assets: List<GhAsset> = emptyList(),
)

private const val TAG = "android-v"

/** La plus récente Release `android-vX.Y.Z` de la réponse [json] de GitHub, avec son APK. */
fun latestRelease(json: String, api: String): Release? =
    ApiJson.decodeFromString(ListSerializer(GhRelease.serializer()), json)
        .filter { !it.draft && !it.prerelease && it.tag.startsWith(TAG) }
        .mapNotNull { r ->
            // Un APK hébergé ailleurs que sur les Releases du dépôt est ignoré.
            val apk = r.assets.firstOrNull { it.name.endsWith(".apk") && TrustedUrls.isApk(it.url, api) } ?: return@mapNotNull null
            Release(r.tag.removePrefix(TAG), apk.url, apk.size, apk.digest?.takeIf { it.startsWith("sha256:") }?.removePrefix("sha256:"))
        }
        .maxWithOrNull { a, b -> compareVersions(a.version, b.version) }

/** Compare `1.2.10` et `1.2.9` numériquement ; un suffixe (`-dev`) est ignoré. */
fun compareVersions(a: String, b: String): Int {
    fun parts(v: String) = v.substringBefore('-').split('.').map { it.toIntOrNull() ?: 0 }
    val pa = parts(a)
    val pb = parts(b)
    for (i in 0 until maxOf(pa.size, pb.size)) {
        val d = pa.getOrElse(i) { 0 } - pb.getOrElse(i) { 0 }
        if (d != 0) return d
    }
    return 0
}
