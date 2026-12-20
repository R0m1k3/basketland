package app.basketland.data

import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.SharedFlow
import okhttp3.HttpUrl
import okhttp3.OkHttpClient
import java.util.concurrent.TimeUnit

/** Session refusée par le serveur (401) : l'appli revient à l'écran de connexion. */
object AuthEvents {
    private val flow = MutableSharedFlow<Unit>(extraBufferCapacity = 8)
    val unauthorized: SharedFlow<Unit> = flow
    internal fun emit() {
        flow.tryEmit(Unit)
    }
}

/** Adresse d'origine du serveur (`https://hôte[:port]`), demandée sur toute écriture. */
fun originOf(base: HttpUrl): String = base.newBuilder().encodedPath("/").query(null).build().toString().trimEnd('/')

/**
 * Client HTTP unique de l'appli (API, vidéo, doublage) : cookie de session, `User-Agent`,
 * `Origin` sur les POST, et signal [AuthEvents] sur tout 401 (sauf `/watching`, ignoré comme sur le site).
 */
fun buildClient(base: HttpUrl, jar: PersistentCookieJar, userAgent: String): OkHttpClient {
    val origin = originOf(base)
    return OkHttpClient.Builder()
        .cookieJar(jar)
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(30, TimeUnit.SECONDS)
        .addInterceptor { chain ->
            val req = chain.request().newBuilder().header("User-Agent", userAgent).apply {
                if (chain.request().method == "POST") header("Origin", origin)
            }.build()
            val res = chain.proceed(req)
            if (res.code == 401 && !req.url.encodedPath.endsWith("/watching")) AuthEvents.emit()
            res
        }
        .build()
}
