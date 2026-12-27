package app.basketland.player

import app.basketland.data.MatchDto
import app.basketland.ui.Version

/** Ce que le lecteur doit ouvrir : flux, type, sous-titres VF éventuels, manifeste du doublage éventuel. */
data class PlaybackPlan(val url: String, val mime: String, val subtitlesUrl: String?, val dubManifestUrl: String?)

const val MIME_HLS = "application/x-mpegURL"
const val MIME_MP4 = "video/mp4"

/**
 * Plan de lecture d'un match. MP4 : `?q=<qualité>` seulement si elle diffère de la qualité par
 * défaut du serveur (comme le site). VF sous-titrée : WebVTT du serveur, décalé de [subDelay]
 * dixièmes de seconde. VF doublée : manifeste.
 */
fun planFor(match: MatchDto, version: Version, quality: String?, defaultQuality: String?, subDelay: Int = 0, absolute: (String) -> String): PlaybackPlan {
    val v = match.video
    val mp4 = v.kind == "mp4"
    val src = v.src ?: "/api/video/${v.okId}/" + if (mp4) "file.mp4" else "master.m3u8"
    var url = absolute(src)
    if (mp4 && quality != null && quality != defaultQuality) url += (if ('?' in url) "&" else "?") + "q=$quality"
    return PlaybackPlan(
        url = url,
        mime = if (mp4) MIME_MP4 else MIME_HLS,
        subtitlesUrl = if (version == Version.VF_SUBS) absolute("/api/matches/${match.id}/subtitles.vtt" + if (subDelay != 0) "?delay=${subDelay / 10.0}" else "") else null,
        dubManifestUrl = if (version == Version.VF_DUB) absolute("/api/matches/${match.id}/dub") else null,
    )
}
