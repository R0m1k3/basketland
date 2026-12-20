package app.basketland.ui

import app.basketland.data.MatchDto
import app.basketland.data.VfState
import app.basketland.ui.common.badges
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class BadgesTest {
    @Test
    fun badgesTable() {
        assertEquals(listOf("Replay", "VF"), badges(MatchDto(1, status = "final", hasReplay = true, hasVf = true, vf = VfState("ready"))))
        assertTrue(badges(MatchDto(2, status = "final", hasReplay = true, vf = VfState("running", 40))).contains("VF 40 %"))
        assertEquals(emptyList<String>(), badges(MatchDto(3, status = "final", hasReplay = false, vf = VfState("ready"))))
    }
}
