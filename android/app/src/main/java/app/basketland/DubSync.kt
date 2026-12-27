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
    /** Bornes du fichier avant de retirer le silence commun à deux tranches. */
    val fileStart: Double = start,
    val fileEnd: Double = end,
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
            DubSync.alignSilence(chunks)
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

/** Une erreur réseau ou de décodage ne doit pas relancer le même fichier
 * quatre fois par seconde. Une nouvelle version de la tranche, ou un saut
 * ailleurs dans le match, reste immédiatement accessible. */
internal class DubRetry {
    private var failedUrl: String? = null
    private var retryAt = 0L

    fun failed(url: String, nowMs: Long) {
        failedUrl = url
        retryAt = nowMs + 5_000L
    }

    fun blocked(url: String, nowMs: Long): Boolean =
        failedUrl == url && nowMs < retryAt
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
    /** Fichiers effectivement enchaînés par le lecteur audio. */
    val playlist: List<DubChunk> = emptyList(),
    /** Un recalage vient d'avoir lieu : attendre que la voix joue pour juger ([DubLead]). */
    val settling: Boolean = false,
)

/**
 * Avance donnée à la voix lors d'un recalage. Sur une Fire TV, le son repart quelques dixièmes de
 * seconde après le saut, pendant que la vidéo continue : sans avance, la voix reste en retard de
 * plus de [DubSync.DRIFT_MAX], on la recale encore, et elle est coupée sans fin. Le retard constaté
 * après chaque recalage corrige l'avance du suivant.
 */
class DubLead {
    var seconds = 0.0
        private set
    private var soughtAt: Long? = null
    private var playingSince: Long? = null

    fun sought(nowMs: Long) {
        soughtAt = nowMs
        playingSince = null
    }

    /** Vrai tant que la voix se remet en route. [late] : retard de la voix sur la vidéo (s). */
    fun settling(nowMs: Long, playing: Boolean, late: Double): Boolean {
        val at = soughtAt ?: return false
        if (playing && playingSince == null) playingSince = nowMs
        val since = playingSince
        if (since == null || nowMs - since < STABLE_MS) {
            if (nowMs - at < GIVE_UP_MS) return true
            soughtAt = null
            return false
        }
        soughtAt = null
        seconds = (seconds + late).coerceIn(0.0, MAX)
        return false
    }

    companion object {
        const val MAX = 1.5
        private const val STABLE_MS = 400L
        private const val GIVE_UP_MS = 5_000L
    }
}

object DubSync {
    const val DRIFT_MAX = 0.15
    const val DUCK_LEVEL = 0.3f
    const val DUCK_RAMP = 0.25
    private const val HOLD = 0.5
    private const val RELEASE = 2.0
    const val DUCK_MERGE_GAP = HOLD + DUCK_RAMP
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

    /** Contrairement au web, ExoPlayer lit les fichiers bout à bout. Si une
     * phrase commence avant la frontière théorique, il rejouerait le silence
     * précédent avant de décaler la voix ou de recharger la suite. Raccorder
     * uniquement dans un blanc connu, avec 20 ms de garde autour des mots. */
    internal fun alignSilence(chunks: MutableList<DubChunk>) {
        for (i in 1 until chunks.size) {
            val a = chunks[i - 1]
            val b = chunks[i]
            if (b.start >= a.end || b.start <= a.start || b.end <= a.end) continue
            val lastWord = a.speech.maxOfOrNull { it[1] } ?: continue
            val firstWord = b.speech.minOfOrNull { it[0] } ?: continue
            val split = when {
                lastWord + 0.02 <= b.start -> b.start
                firstWord - 0.02 >= a.end -> a.end
                lastWord + 0.04 <= firstWord -> (lastWord + firstWord) / 2
                else -> continue
            }
            if (split !in b.start..a.end) continue
            chunks[i - 1] = a.copy(end = split)
            chunks[i] = b.copy(start = split)
        }
    }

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

    /** Un texte corrigé garde son numéro de tranche mais change d'URL.
     * null conserve la file, une liste vide l'invalide, sinon seule la
     * suite change. Ne jamais interrompre la phrase en cours pour la suite. */
    fun revisedPlaylist(loaded: List<DubChunk>, index: Int, chunks: List<DubChunk>): List<DubChunk>? {
        if (loaded.isEmpty()) return null
        val current = loaded.getOrNull(index) ?: return emptyList()
        fun DubChunk.sameAudio(other: DubChunk) =
            idx == other.idx && url == other.url && start == other.start && end == other.end &&
                fileStart == other.fileStart && fileEnd == other.fileEnd
        val live = chunks.firstOrNull { it.sameAudio(current) } ?: return emptyList()
        val next = loaded.take(index) + playlistFrom(chunks, live).take(MAX_PLAYLIST - index)
        if (next.size == loaded.size && next.indices.all { next[it].sameAudio(loaded[it]) }) return null
        return next
    }

    /** Temps réellement entendu sur la piste française. Pendant un
     * rechargement, une perte de focus ou un recalage, laisser la VO à plein. */
    fun audibleAt(
        videoSec: Double,
        videoPlaying: Boolean,
        audio: DubChunk?,
        offsetSec: Double,
        audioPlaying: Boolean,
    ): Double? {
        if (!videoPlaying || !audioPlaying || audio == null || offsetSec < 0.0) return null
        val t = audio.start + offsetSec
        return t.takeIf { it < audio.end && abs(it - videoSec) <= DRIFT_MAX }
    }

    fun decide(i: SyncInput): SyncDecision {
        if (!isNormalRate(i.speed)) return SyncDecision.Silent
        val c = chunkAt(i.chunks, i.videoSec) ?: return SyncDecision.Silent
        val offset = (i.videoSec - c.start).coerceAtLeast(0.0)
        if (i.audioChunkIdx != c.idx || i.audioSec == null) {
            // À la jonction, l'un des deux lecteurs peut avoir quelques ms
            // d'avance. Recharger la même suite couperait le premier mot.
            if (i.videoPlaying && i.audioReady && i.audioSec != null &&
                abs(i.audioSec - i.videoSec) <= DRIFT_MAX &&
                i.playlist.any { it.idx == i.audioChunkIdx } &&
                i.playlist.any { it.idx == c.idx && it.url == c.url }
            ) {
                return SyncDecision.Steady(true)
            }
            return SyncDecision.Load(playlistFrom(i.chunks, c), offset, i.videoPlaying)
        }
        if (i.audioReady && !i.settling && abs(i.audioSec - i.videoSec) > DRIFT_MAX) {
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

    /** Comme sur le web, ignorer les respirations puis laisser remonter la salle. */
    private fun roomGain(elapsed: Double, level: Float): Float {
        val x = elapsed - HOLD
        if (x <= 0) return level
        if (x >= RELEASE) return 1f
        return level + (1f - level) * (x / RELEASE).toFloat()
    }

    /** À chaque reprise, repartir du niveau réellement atteint dans la pause. */
    fun duckGainAt(t: Double, merged: List<DoubleArray>, level: Float = DUCK_LEVEL, ramp: Double = DUCK_RAMP): Float {
        var prev = Double.NEGATIVE_INFINITY
        for (s in merged) {
            val a = s[0]
            val b = s[1]
            if (t < a) {
                val start = maxOf(prev, a - ramp)
                if (t <= start) return roomGain(t - prev, level)
                val from = roomGain(start - prev, level)
                return level + (from - level) * ((a - t) / (a - start)).toFloat()
            }
            if (t <= b) return level
            prev = b
        }
        return roomGain(t - prev, level)
    }

    /** Adresse du manifeste ; `?t=` (signe de vie du spectateur) seulement quand la vidéo joue. */
    fun manifestUrl(base: String, videoSec: Double, playing: Boolean): String =
        if (playing) "$base${if (base.contains('?')) '&' else '?'}t=${"%.1f".format(java.util.Locale.ROOT, videoSec.coerceAtLeast(0.0))}" else base

    /** Une piste terminée peut avoir été corrigée. La relire après un
     * déplacement du spectateur, sans interrogation périodique en continu. */
    fun nextPollDelayMs(m: DubManifest?, afterSeek: Boolean): Long? = when {
        afterSeek -> SEEK_POLL_MS
        m != null && m.ready -> null
        else -> POLL_MS
    }
}
