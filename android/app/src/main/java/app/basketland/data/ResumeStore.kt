package app.basketland.data

import android.content.SharedPreferences

/**
 * Position de reprise par match, gardée sur la TV seulement. Une position trop proche du début
 * (< 30 s) ou de la fin (< 60 s) n'est pas gardée : elle efface l'ancienne.
 */
class ResumeStore(private val prefs: SharedPreferences) {
    fun get(matchId: Int): Long? = prefs.getLong(key(matchId), -1L).takeIf { it >= 0 }

    fun set(matchId: Int, sec: Long, durationSec: Long?) {
        val nearEnd = durationSec != null && durationSec - sec < END_MARGIN
        val e = prefs.edit()
        if (sec < START_MARGIN || nearEnd) e.remove(key(matchId)) else e.putLong(key(matchId), sec)
        e.apply()
    }

    private fun key(id: Int) = "resume:$id"

    private companion object {
        const val START_MARGIN = 30L
        const val END_MARGIN = 60L
    }
}
