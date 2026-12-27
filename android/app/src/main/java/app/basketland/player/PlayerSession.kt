package app.basketland.player

import app.basketland.data.AuthEvents
import app.basketland.data.ResumeStore
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/** Lecture vue du reste de l'appli (ExoPlayer + doublage derrière, voir [ExoPlayback]). */
interface Playback {
    val positionSec: Long
    val isPlaying: Boolean
    fun start(plan: PlaybackPlan, startSec: Long)
    fun seekTo(sec: Long)
    /** Libère tout (vidéo et voix du doublage). */
    fun release()
    fun onPlayingChanged(cb: (Boolean) -> Unit)
}

/**
 * Une séance de lecture : signale au serveur qu'on regarde (au démarrage de la lecture puis
 * toutes les 20 s), garde la position de reprise (toutes les 10 s et à l'arrêt), s'arrête si la
 * session expire. [stop] libère tout et peut être appelé plusieurs fois.
 */
class PlayerSession(
    private val playback: Playback,
    private val watching: suspend (matchId: Int, t: Int) -> Unit,
    private val resume: ResumeStore,
    private val matchId: Int,
    private val durationSec: Long?,
    private val scope: CoroutineScope,
    private val onUnauthorized: () -> Unit = {},
) {
    private val jobs = mutableListOf<Job>()
    private var stopped = false

    fun start(plan: PlaybackPlan, startSec: Long) {
        if (stopped) return
        playback.start(plan, startSec)
        if (jobs.isNotEmpty()) return
        playback.onPlayingChanged { playing ->
            if (playing && !stopped) scope.launch { watching(matchId, playback.positionSec.toInt()) }
        }
        jobs += scope.launch {
            while (true) {
                delay(WATCHING_MS)
                if (playback.isPlaying) watching(matchId, playback.positionSec.toInt())
            }
        }
        jobs += scope.launch {
            while (true) {
                delay(RESUME_MS)
                resume.set(matchId, playback.positionSec, durationSec)
            }
        }
        jobs += scope.launch {
            AuthEvents.unauthorized.first()
            stop()
            onUnauthorized()
        }
    }

    fun seekBy(deltaSec: Int) {
        if (!stopped) playback.seekTo((playback.positionSec + deltaSec).coerceAtLeast(0))
    }

    fun seekTo(sec: Long) {
        if (!stopped) playback.seekTo(sec.coerceAtLeast(0))
    }

    /** Relance le flux (autre qualité) à la position actuelle. */
    fun restartWith(plan: PlaybackPlan) {
        if (!stopped) playback.start(plan, playback.positionSec)
    }

    /** Lecture terminée : la reprise est effacée. */
    fun ended() {
        if (stopped) return
        resume.set(matchId, 0, durationSec)
        stopped = true
        jobs.forEach { it.cancel() }
        playback.release()
    }

    fun stop() {
        if (stopped) return
        stopped = true
        resume.set(matchId, playback.positionSec, durationSec)
        jobs.forEach { it.cancel() }
        playback.release()
    }

    private companion object {
        const val WATCHING_MS = 20_000L
        const val RESUME_MS = 10_000L
    }
}
