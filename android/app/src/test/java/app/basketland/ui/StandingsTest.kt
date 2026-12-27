package app.basketland.ui

import app.basketland.data.Conference
import app.basketland.data.StandingRow
import app.basketland.data.StandingsPage
import app.basketland.ui.standings.frenchStreak
import app.basketland.ui.standings.standingsRows
import org.junit.Assert.assertEquals
import org.junit.Test

class StandingsTest {
    @Test
    fun sortedBySeed() {
        val p = StandingsPage(
            listOf(
                Conference("Conférence Est", listOf(StandingRow("BOS", seed = 2), StandingRow("DET", seed = 1))),
                Conference("Conférence Ouest", listOf(StandingRow("OKC", seed = 1))),
            ),
        )
        val r = standingsRows(p)
        assertEquals(listOf("Conférence Est", "Conférence Ouest"), r.map { it.first })
        assertEquals(listOf("DET", "BOS"), r[0].second.map { it.abbr })
    }

    @Test
    fun serieEnFrancais() = assertEquals(listOf("V3", "D2", "–"), listOf("W3", "L2", "").map(::frenchStreak))
}
