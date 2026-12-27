package app.basketland.ui

/** Version jouée : VO, VF en sous-titres, VF doublée. */
enum class Version { VO, VF_SUBS, VF_DUB }

data class PlayerArgs(val id: Int, val version: Version, val startSec: Long)

/** Destinations de la navigation (motifs pour le NavHost, et fonctions qui les remplissent). */
object Routes {
    const val LOGIN = "login"
    const val HOME = "home"
    const val DAY = "day?d={d}"
    const val MATCH = "match/{id}"
    const val PLAYER = "player/{id}/{version}/{start}"
    const val STANDINGS = "standings"
    const val EUROLEAGUE = "euroleague"
    const val UPDATE = "update"

    fun day(date: String?): String = if (date == null) "day" else "day?d=$date"
    fun match(id: Int): String = "match/$id"
    fun player(id: Int, version: Version, startSec: Long): String = "player/$id/${version.name}/$startSec"

    /** Lit une route de lecteur ; null si ce n'en est pas une. */
    fun parsePlayer(route: String): PlayerArgs? {
        val p = route.split('/')
        if (p.size != 4 || p[0] != "player") return null
        val id = p[1].toIntOrNull() ?: return null
        val v = Version.entries.firstOrNull { it.name == p[2] } ?: return null
        val s = p[3].toLongOrNull() ?: return null
        return PlayerArgs(id, v, s)
    }
}
