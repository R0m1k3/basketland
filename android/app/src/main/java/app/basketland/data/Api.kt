package app.basketland.data

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.KSerializer
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.HttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import java.io.IOException

sealed interface ApiResult<out T> {
    data class Ok<T>(val value: T) : ApiResult<T>
    data object Unauthorized : ApiResult<Nothing>
    /** Réseau coupé, serveur en erreur, page introuvable : message prêt à afficher. */
    data class Failed(val message: String) : ApiResult<Nothing>
}

/** Connexion par code (`/appareil`), isolée pour être testée sans réseau. */
interface DeviceAuth {
    suspend fun deviceStart(name: String): ApiResult<DeviceStart>
    suspend fun devicePoll(code: String): ApiResult<String>
}

/** API JSON du conteneur BasketLand (voir le contrat dans le plan Fire TV). */
class Api(private val client: OkHttpClient, private val base: HttpUrl) : DeviceAuth {

    /** Adresse à ouvrir sur un autre appareil pour valider le code (`hôte/appareil`). */
    val deviceUrl: String get() = base.host + (if (base.port != 443 && base.port != 80) ":${base.port}" else "") + "/appareil"

    val http: OkHttpClient get() = client

    /** Adresse absolue d'un chemin du serveur (`/api/…`, `/logos/…`) ; une URL complète est rendue telle quelle. */
    fun absolute(path: String): String =
        if (path.startsWith("http://") || path.startsWith("https://")) path
        else base.resolve(path)?.toString() ?: path

    suspend fun home() = get("/api/pages/home", HomePage.serializer())
    suspend fun day(date: String?) = get("/api/pages/matchs" + (date?.let { "?d=$it" } ?: ""), DayPage.serializer())
    suspend fun match(id: Int) = get("/api/pages/matchs/$id", MatchPage.serializer())
    suspend fun standings() = get("/api/pages/classement", StandingsPage.serializer())
    suspend fun euroleague() = get("/api/pages/euroleague", EuroleaguePage.serializer())
    suspend fun subtitlesStatus(id: Int): ApiResult<String> =
        get("/api/matches/$id/subtitles", SubtitlesResponse.serializer()).map { it.commentary.status }
    suspend fun dubStatus(id: Int) = get("/api/matches/$id/dub", DubStatus.serializer())
    suspend fun qualities(okId: String) = get("/api/video/$okId/qualities", Qualities.serializer())

    override suspend fun deviceStart(name: String) =
        post("/api/auth/device/start", buildJsonObject { put("name", name) }, DeviceStart.serializer())
    override suspend fun devicePoll(code: String): ApiResult<String> =
        post("/api/auth/device/poll", buildJsonObject { put("device_code", code) }, StatusOnly.serializer()).map { it.status }
    suspend fun watching(id: Int, t: Int): ApiResult<Unit> =
        post("/api/matches/$id/watching", buildJsonObject { put("t", t) }, null)

    private suspend fun <T> get(path: String, s: KSerializer<T>): ApiResult<T> =
        call(Request.Builder().url(absolute(path)).header("Accept", "application/json").build(), s)

    private suspend fun <T> post(path: String, body: JsonObject, s: KSerializer<T>?): ApiResult<T> =
        call(
            Request.Builder().url(absolute(path)).header("Accept", "application/json")
                .post(body.toString().toRequestBody(JSON)).build(),
            s,
        )

    @Suppress("UNCHECKED_CAST")
    private suspend fun <T> call(req: Request, s: KSerializer<T>?): ApiResult<T> = withContext(Dispatchers.IO) {
        try {
            client.newCall(req).execute().use { res ->
                when {
                    res.code == 401 -> ApiResult.Unauthorized
                    res.code == 404 -> ApiResult.Failed("Introuvable")
                    res.code == 429 -> ApiResult.Failed(TOO_MANY)
                    !res.isSuccessful -> ApiResult.Failed("Erreur du serveur (${res.code})")
                    s == null -> ApiResult.Ok(Unit as T)
                    else -> ApiResult.Ok(ApiJson.decodeFromString(s, res.body!!.string()))
                }
            }
        } catch (e: IOException) {
            ApiResult.Failed("Serveur injoignable")
        } catch (e: kotlinx.serialization.SerializationException) {
            ApiResult.Failed("Réponse du serveur illisible")
        }
    }

    companion object {
        const val TOO_MANY = "Trop d'essais, réessayez dans quelques minutes"
        private val JSON = "application/json; charset=utf-8".toMediaType()
    }
}

inline fun <A, B> ApiResult<A>.map(f: (A) -> B): ApiResult<B> = when (this) {
    is ApiResult.Ok -> ApiResult.Ok(f(value))
    is ApiResult.Failed -> this
    ApiResult.Unauthorized -> ApiResult.Unauthorized
}
