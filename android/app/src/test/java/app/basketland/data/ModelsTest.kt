package app.basketland.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ModelsTest {
    private fun res(name: String) = javaClass.getResource("/pages/$name.json")!!.readText()

    @Test
    fun parsesHome() {
        val home = ApiJson.decodeFromString(HomePage.serializer(), res("home"))
        val m = (home.replays + home.live).first()
        assertTrue(m.home.abbr.isNotEmpty())
        assertEquals("hls", m.video.kind)
        assertTrue(home.days.isNotEmpty())
        val day = ApiJson.decodeFromString(DayPage.serializer(), res("matchs"))
        assertTrue(day.day!!.games.isNotEmpty())
        val st = ApiJson.decodeFromString(StandingsPage.serializer(), res("classement"))
        assertTrue(st.conferences.first().rows.isNotEmpty())
    }

    @Test
    fun parsesMatchPageWithoutVf() {
        val p = ApiJson.decodeFromString(MatchPage.serializer(), res("match"))
        assertEquals(401909880, p.match.id)
        assertEquals("LAL", p.match.home.abbr)
        assertEquals(129, p.match.home.score)
        assertEquals("11655461160542", p.match.video.okId)
        assertEquals(7480.0, p.match.video.duration!!, 0.0)
        assertTrue(p.hasVideo)
        assertNull(p.match.vf)
        assertNotNull(p.linescore)
    }
}
