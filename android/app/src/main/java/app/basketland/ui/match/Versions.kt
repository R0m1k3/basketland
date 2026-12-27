package app.basketland.ui.match

import app.basketland.ui.Version

data class VersionOption(val version: Version, val playable: Boolean, val label: String)

/**
 * Versions proposées sur la fiche. VO dès qu'il y a une vidéo ; VF sous-titrée quand la
 * traduction est prête (`queued`/`running` : « VF en préparation ») ; VF doublée quand le
 * doublage est prêt (`waiting`/`running`/`partial` : « Doublage en cours »). Le reste est masqué.
 */
fun versions(hasVideo: Boolean, subtitles: String, dub: String, dubPct: Int?): List<VersionOption> {
    if (!hasVideo) return emptyList()
    val out = mutableListOf(VersionOption(Version.VO, true, "VO"))
    when (subtitles) {
        "ready" -> out += VersionOption(Version.VF_SUBS, true, "VF sous-titrée")
        "queued", "running" -> out += VersionOption(Version.VF_SUBS, false, "VF en préparation")
    }
    when (dub) {
        "ready" -> out += VersionOption(Version.VF_DUB, true, "VF doublée")
        "waiting", "running", "partial" ->
            out += VersionOption(Version.VF_DUB, false, "Doublage en cours" + (dubPct?.let { " ($it %)" } ?: ""))
    }
    return out
}

/** Version proposée d'office : la dernière choisie si elle est prête, sinon la VF doublée, puis sous-titrée (comme le site). */
fun defaultVersion(options: List<VersionOption>, last: Version?): Version? {
    val ready = options.filter { it.playable }.map { it.version }
    return listOfNotNull(last, Version.VF_DUB, Version.VF_SUBS, Version.VO).firstOrNull { it in ready }
}
