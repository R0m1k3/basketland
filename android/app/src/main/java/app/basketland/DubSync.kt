package app.basketland

import java.net.URI
import kotlin.math.abs

/**
 * Logique de calage de la VF doublée (sans dépendance Android, testée en JVM) : choix de la
 * tranche, décisions de resynchronisation, gain de la VO pendant la parole française.
 * Transposée de l'ancien `dubPlayer.ts` du lecteur web. Temps en secondes VIDÉO absolues.
 */

/** Une tranche du manifeste : son t = 0 correspond au temps vidéo [start]. */
data class DubChunk(
    val idx: Int,
    val start: Double,
    val end: Double,
    val url: String,
    /** Intervalles (temps vidéo) où la voix française parle. */
    val speech: List<DoubleArray>,
)

data class DubManifest(val status: String, val chunks: List<DubChunk>) {
    /** Le manifeste est complet : plus besoin de l'interroger. */
    val ready: Boolean get() = status == "ready"

    companion object {
        /** Valide la réponse du serveur (champs faux ou tranches hors du site ignorés). Jamais d'exception. */
        fun parse(json: String, base: String): DubManifest? {
            val o = try {
                org.json.JSONObject(json)
            } catch (_: Exception) {
                return null
            }
            val baseUri = try {
                URI(base)
            } catch (_: Exception) {
                return null
            }
            val arr = o.optJSONArray("chunks")
            val chunks = ArrayList<DubChunk>()
            if (arr != null) {
                for (i in 0 until arr.length()) {
                    val c = arr.optJSONObject(i) ?: continue
                    val start = c.optDouble("start", Double.NaN)
                    val end = c.optDouble("end", Double.NaN)
                    if (!start.isFinite() || !end.isFinite() || end <= start) continue
                    val url = resolve(baseUri, c.optString("url")) ?: continue
                    val speech = ArrayList<DoubleArray>()
                    val sp = c.optJSONArray("speech")
                    if (sp != null) {
                        for (j in 0 until sp.length()) {
                            val p = sp.optJSONArray(j) ?: continue
                            val a = p.optDouble(0, Double.NaN)
                            val b = p.optDouble(1, Double.NaN)
                            if (a.isFinite() && b.isFinite() && b > a) speech.add(doubleArrayOf(a, b))
                        }
                    }
                    chunks.add(DubChunk(c.optInt("idx", chunks.size), start, end, url, speech))
                }
            }
            chunks.sortBy { it.start }
            return DubManifest(o.optString("status", "none"), chunks)
        }

        /** Adresse absolue d'une tranche, acceptée seulement sur l'origine (https) du manifeste. */
        fun resolve(base: URI, rel: String): String? {
            if (rel.isBlank()) return null
            return try {
                val u = base.resolve(rel)
                if (u.scheme == "https" && u.host == base.host && u.port == base.port) u.toString() else null
            } catch (_: Exception) {
                null
            }
        }
    }
}

sealed class SyncDecision {
    /** Pas de VF ici (tranche absente, vitesse ≠ ×1) : audio arrêté, VO à plein. */
    object Silent : SyncDecision()

    /** Charger [chunks] (la tranche courante puis ses suivantes contiguës), démarrer à [offsetSec] de la première. */
    data class Load(val chunks: List<DubChunk>, val offsetSec: Double, val play: Boolean) : SyncDecision()

    /** Recaler l'audio dans la tranche en cours, à [offsetSec] de son début. */
    data class Seek(val offsetSec: Double, val play: Boolean) : SyncDecision()

    /** Rien à corriger ; [play] = l'audio doit jouer. */
    data class Steady(val play: Boolean) : SyncDecision()
}

/** Ce que le lecteur sait à l'instant du calage. */
data class SyncInput(
    val videoSec: Double,
    /** La vidéo avance (lecture voulue ET tampon prêt). */
    val videoPlaying: Boolean,
    val speed: Double,
    val chunks: List<DubChunk>,
    /** idx de la tranche chargée dans l'audio (null : rien de chargé / fini). */
    val audioChunkIdx: Int?,
    /** Temps vidéo auquel est l'audio (début de sa tranche + position). */
    val audioSec: Double?,
    /** L'audio a assez de tampon (sinon on ne juge pas la dérive). */
    val audioReady: Boolean,
)

object DubSync {
    const val DRIFT_MAX = 0.15
    const val DUCK_LEVEL = 0.2f
    const val DUCK_RAMP = 0.15
    const val DUCK_MERGE_GAP = 0.5
    const val POLL_MS = 15_000L
    const val SEEK_POLL_MS = 1_000L
    /** Tranches chargées d'avance dans la playlist de l'audio (la courante comprise). */
    const val MAX_PLAYLIST = 3
    /** Écart max (s) entre la fin d'une tranche et le début de la suivante pour les enchaîner sans blanc. */
    const val CONTIGUOUS_GAP = 0.25

    fun isNormalRate(speed: Double) = abs(speed - 1.0) < 0.01

    /** Tranche qui couvre [t] (start ≤ t < end) ; la dernière commencée en cas de recouvrement. */
    fun chunkAt(chunks: List<DubChunk>, t: Double): DubChunk? =
        chunks.lastOrNull { it.start <= t && t < it.end }

    /** [first] puis les tranches qui la prolongent sans trou. */
    fun playlistFrom(chunks: List<DubChunk>, first: DubChunk): List<DubChunk> {
        val out = arrayListOf(first)
        var cur = first
        while (out.size < MAX_PLAYLIST) {
            val next = chunks.firstOrNull { it.idx != cur.idx && it.start >= cur.start && abs(it.start - cur.end) <= CONTIGUOUS_GAP && it.end > cur.end }
                ?: break
            out.add(next)
            cur = next
        }
        return out
    }

    fun decide(i: SyncInput): SyncDecision {
        if (!isNormalRate(i.speed)) return SyncDecision.Silent
        val c = chunkAt(i.chunks, i.videoSec) ?: return SyncDecision.Silent
        val offset = (i.videoSec - c.start).coerceAtLeast(0.0)
        if (i.audioChunkIdx != c.idx || i.audioSec == null) {
            return SyncDecision.Load(playlistFrom(i.chunks, c), offset, i.videoPlaying)
        }
        if (i.audioReady && abs(i.audioSec - i.videoSec) > DRIFT_MAX) {
            return SyncDecision.Seek(offset, i.videoPlaying)
        }
        return SyncDecision.Steady(i.videoPlaying)
    }

    /** Trie et fusionne les intervalles séparés de moins de [gap] secondes. */
    fun mergeSpeech(chunks: List<DubChunk>, gap: Double = DUCK_MERGE_GAP): List<DoubleArray> {
        val sorted = chunks.flatMap { it.speech }.filter { it[1] > it[0] }.sortedBy { it[0] }
        val out = ArrayList<DoubleArray>()
        for (s in sorted) {
            val last = out.lastOrNull()
            if (last != null && s[0] - last[1] < gap) last[1] = maxOf(last[1], s[1])
            else out.add(doubleArrayOf(s[0], s[1]))
        }
        return out
    }

    /**
     * Gain de la VO à l'instant [t] (1 = plein) : rampe descendante sur les [ramp] s AVANT chaque
     * phrase, [level] pendant, rampe montante sur les [ramp] s APRÈS. [merged] : sortie de [mergeSpeech].
     */
    fun duckGainAt(t: Double, merged: List<DoubleArray>, level: Float = DUCK_LEVEL, ramp: Double = DUCK_RAMP): Float {
        var g = 1f
        for (s in merged) {
            val a = s[0]
            val b = s[1]
            if (a - ramp > t) break
            val v = when {
                t < a -> 1f - (1f - level) * ((t - (a - ramp)) / ramp).toFloat()
                t <= b -> level
                t < b + ramp -> level + (1f - level) * ((t - b) / ramp).toFloat()
                else -> 1f
            }
            if (v < g) g = v
        }
        return g
    }

    /** Adresse du manifeste ; `?t=` (signe de vie du spectateur) seulement quand la vidéo joue. */
    fun manifestUrl(base: String, videoSec: Double, playing: Boolean): String =
        if (playing) "$base${if (base.contains('?')) '&' else '?'}t=${"%.1f".format(java.util.Locale.ROOT, videoSec.coerceAtLeast(0.0))}" else base

    /** Délai avant la prochaine interrogation ; null = manifeste complet, on arrête. */
    fun nextPollDelayMs(m: DubManifest?, afterSeek: Boolean): Long? = when {
        m != null && m.ready -> null
        afterSeek -> SEEK_POLL_MS
        else -> POLL_MS
    }
}
