package app.basketland.ui.common

import app.basketland.data.MatchDto
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.util.Locale

const val REPLAY = "Replay"

/**
 * Pastilles d'une carte de match : « Replay » si la vidéo est là, puis l'état de la VF
 * (« VF » prête, « VF 40 % » en cours). Rien tant qu'il n'y a pas de replay.
 * Le doublage n'apparaît pas ici : les listes du serveur ne le donnent pas (voir la fiche).
 */
fun badges(m: MatchDto): List<String> {
    if (!m.hasReplay) return emptyList()
    val out = mutableListOf(REPLAY)
    val vf = m.vf
    when {
        m.hasVf || vf?.state == "ready" -> out += "VF"
        vf?.state == "running" || vf?.state == "partial" -> out += if (vf.pct != null) "VF ${vf.pct} %" else "VF en cours"
    }
    return out
}

private val DAY_FMT = DateTimeFormatter.ofPattern("EEEE d MMMM", Locale.FRENCH)

/** `2026-10-29` → « Jeudi 29 octobre » ; texte d'origine s'il ne se lit pas. */
fun frenchDay(key: String): String =
    runCatching { LocalDate.parse(key).format(DAY_FMT).replaceFirstChar { it.uppercase() } }.getOrDefault(key)

/** Ligne d'état sous les équipes : heure (Paris) avant le match, « En direct », « Terminé ». */
fun statusLine(m: MatchDto): String = when (m.status) {
    "final" -> "Terminé"
    "live" -> "En direct · " + m.statusDetail.ifEmpty { m.clockDisplay }
    else -> m.timeParis
}
