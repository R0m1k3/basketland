package app.basketland.data

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** Décodeur commun : champs inconnus ignorés (le serveur en envoie bien plus que l'appli n'en lit). */
val ApiJson = Json {
    ignoreUnknownKeys = true
    explicitNulls = false
    coerceInputValues = true
}

@Serializable
data class Team(
    val abbr: String = "",
    val name: String = "",
    val score: Int? = null,
    /** Relatif pour la NBA (`/logos/nba/96/lal.webp`), absolu sinon. */
    val logo: String? = null,
)

@Serializable
data class Video(
    val available: Boolean = false,
    @SerialName("ok_id") val okId: String? = null,
    val duration: Double? = null,
    /** `hls` ou `mp4`. */
    val kind: String? = null,
    val src: String? = null,
)

@Serializable
data class VfState(val state: String = "none", val pct: Int? = null)

@Serializable
data class MatchDto(
    val id: Int,
    @SerialName("day_paris") val dayParis: String = "",
    @SerialName("time_paris") val timeParis: String = "",
    /** `scheduled`, `live` ou `final`. */
    val status: String = "scheduled",
    @SerialName("status_detail") val statusDetail: String = "",
    val period: Int = 0,
    @SerialName("clock_display") val clockDisplay: String = "",
    val home: Team = Team(),
    val away: Team = Team(),
    val video: Video = Video(),
    // Présents dans les listes seulement (pas sur la fiche).
    val hasReplay: Boolean = false,
    val hasVf: Boolean = false,
    val vf: VfState? = null,
)

@Serializable
data class DayGroup(val key: String = "", val games: List<MatchDto> = emptyList())

@Serializable
data class HomePage(
    val today: String = "",
    val live: List<MatchDto> = emptyList(),
    val replays: List<MatchDto> = emptyList(),
    val days: List<DayGroup> = emptyList(),
)

@Serializable
data class Day(
    val games: List<MatchDto> = emptyList(),
    val prev: String? = null,
    val next: String? = null,
)

@Serializable
data class DayPage(val selected: String? = null, val day: Day? = null)

@Serializable
data class Period(val label: String = "", val away: Int? = null, val home: Int? = null)

@Serializable
data class Linescore(val periods: List<Period> = emptyList(), val away: Int? = null, val home: Int? = null)

@Serializable
data class MatchPage(
    val match: MatchDto,
    val linescore: Linescore? = null,
    @SerialName("has_video") val hasVideo: Boolean = false,
)

@Serializable
data class StandingRow(
    val abbr: String = "",
    val name: String = "",
    val wins: Int = 0,
    val losses: Int = 0,
    val pct: String = "",
    val gb: String = "",
    val streak: String = "",
    val last10: String = "",
    val seed: Int = 0,
)

@Serializable
data class Conference(val conference: String = "", val rows: List<StandingRow> = emptyList())

@Serializable
data class StandingsPage(val conferences: List<Conference> = emptyList())

@Serializable
data class EuroTeam(val name: String = "", val crest: String? = null, val score: Int? = null)

@Serializable
data class EuroGame(
    val home: EuroTeam = EuroTeam(),
    val away: EuroTeam = EuroTeam(),
    @SerialName("day_paris") val dayParis: String = "",
    @SerialName("time_paris") val timeParis: String = "",
    val status: String = "",
    @SerialName("round_label") val roundLabel: String = "",
)

@Serializable
data class EuroStanding(
    val position: Int = 0,
    val name: String = "",
    val crest: String? = null,
    val wins: Int = 0,
    val losses: Int = 0,
    val diff: Int = 0,
)

@Serializable
data class EuroleaguePage(
    val upcoming: List<EuroGame> = emptyList(),
    val results: List<EuroGame> = emptyList(),
    val standings: List<EuroStanding> = emptyList(),
)

@Serializable
data class Progress(val done: Int = 0, val total: Int = 0)

@Serializable
data class DubStatus(val status: String = "none", val progress: Progress? = null) {
    /** Avancement en pour cent, si le serveur le donne. */
    val pct: Int? get() = progress?.takeIf { it.total > 0 }?.let { it.done * 100 / it.total }
}

@Serializable
data class Quality(val name: String = "", val height: Int? = null)

@Serializable
data class Qualities(val qualities: List<Quality> = emptyList(), val default: String? = null)

@Serializable
data class DeviceStart(
    @SerialName("device_code") val deviceCode: String,
    @SerialName("user_code") val userCode: String,
    @SerialName("expires_in") val expiresIn: Int = 600,
    val interval: Int = 3,
)

@Serializable
internal data class StatusOnly(val status: String = "")

@Serializable
internal data class Commentary(val status: String = "none")

@Serializable
internal data class SubtitlesResponse(val commentary: Commentary = Commentary())
