package app.basketland.ui.theme

import androidx.compose.ui.graphics.Color
import app.basketland.data.Team

/** Habillage d'une équipe. [accent] : couleur lisible sur fond sombre. */
data class TeamStyle(val city: String, val nick: String, val primary: Color, val accent: Color)

/** Les 30 franchises NBA, reprises de `src/lib/teams.ts` (abréviations ESPN). */
private val TEAMS: Map<String, TeamStyle> = mapOf(
    "ATL" to TeamStyle("Atlanta", "Hawks", Color(0xFFC8102E), Color(0xFFFF4D5A)),
    "BOS" to TeamStyle("Boston", "Celtics", Color(0xFF007A33), Color(0xFF2FBF6B)),
    "BKN" to TeamStyle("Brooklyn", "Nets", Color(0xFF111111), Color(0xFFE8E8E8)),
    "CHA" to TeamStyle("Charlotte", "Hornets", Color(0xFF1D1160), Color(0xFF21B3C6)),
    "CHI" to TeamStyle("Chicago", "Bulls", Color(0xFFCE1141), Color(0xFFFF3D63)),
    "CLE" to TeamStyle("Cleveland", "Cavaliers", Color(0xFF860038), Color(0xFFFDBB30)),
    "DET" to TeamStyle("Detroit", "Pistons", Color(0xFFC8102E), Color(0xFF4F8CFF)),
    "IND" to TeamStyle("Indiana", "Pacers", Color(0xFF002D62), Color(0xFFFDBB30)),
    "MIA" to TeamStyle("Miami", "Heat", Color(0xFF98002E), Color(0xFFF9A01B)),
    "MIL" to TeamStyle("Milwaukee", "Bucks", Color(0xFF00471B), Color(0xFF5FBF5A)),
    "NY" to TeamStyle("New York", "Knicks", Color(0xFF006BB6), Color(0xFFF58426)),
    "ORL" to TeamStyle("Orlando", "Magic", Color(0xFF0077C0), Color(0xFF3DA9FF)),
    "PHI" to TeamStyle("Philadelphie", "76ers", Color(0xFF006BB6), Color(0xFFED174C)),
    "TOR" to TeamStyle("Toronto", "Raptors", Color(0xFFCE1141), Color(0xFFFF3D63)),
    "WSH" to TeamStyle("Washington", "Wizards", Color(0xFF002B5C), Color(0xFFE31837)),
    "DAL" to TeamStyle("Dallas", "Mavericks", Color(0xFF00538C), Color(0xFF2E9BFF)),
    "DEN" to TeamStyle("Denver", "Nuggets", Color(0xFF0E2240), Color(0xFFFEC524)),
    "GS" to TeamStyle("Golden State", "Warriors", Color(0xFF1D428A), Color(0xFFFFC72C)),
    "HOU" to TeamStyle("Houston", "Rockets", Color(0xFFCE1141), Color(0xFFFF3D63)),
    "LAC" to TeamStyle("Los Angeles", "Clippers", Color(0xFFC8102E), Color(0xFF3D8BFF)),
    "LAL" to TeamStyle("Los Angeles", "Lakers", Color(0xFF552583), Color(0xFFFDB927)),
    "MEM" to TeamStyle("Memphis", "Grizzlies", Color(0xFF12173F), Color(0xFF7D9BD6)),
    "MIN" to TeamStyle("Minnesota", "Timberwolves", Color(0xFF0C2340), Color(0xFF78BE20)),
    "NO" to TeamStyle("La Nouvelle-Orléans", "Pelicans", Color(0xFF0C2340), Color(0xFFC8A86B)),
    "OKC" to TeamStyle("Oklahoma City", "Thunder", Color(0xFF007AC1), Color(0xFFEF5B3A)),
    "PHX" to TeamStyle("Phoenix", "Suns", Color(0xFF1D1160), Color(0xFFE56020)),
    "POR" to TeamStyle("Portland", "Trail Blazers", Color(0xFFE03A3E), Color(0xFFFF5A5E)),
    "SA" to TeamStyle("San Antonio", "Spurs", Color(0xFF000000), Color(0xFFC4CED4)),
    "SAC" to TeamStyle("Sacramento", "Kings", Color(0xFF5A2D81), Color(0xFFA974E6)),
    "UTAH" to TeamStyle("Utah", "Jazz", Color(0xFF3E2680), Color(0xFF9B7BFF)),
)

/** Une des 30 franchises (son logo est dans l'appli). */
fun isNba(abbr: String): Boolean = abbr.uppercase() in TEAMS

/** Équipe hors NBA (adversaire de présaison, Euroleague) : son nom, sans couleur propre. */
fun teamStyle(t: Team): TeamStyle = TEAMS[t.abbr.uppercase()] ?: TeamStyle("", t.name.ifEmpty { t.abbr }, Palette.ink700, Palette.muted)
