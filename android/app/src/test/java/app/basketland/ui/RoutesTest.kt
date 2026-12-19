package app.basketland.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RoutesTest {
    @Test
    fun playerRouteRoundTrip() {
        val r = Routes.player(42, Version.VF_DUB, 125)
        assertEquals(PlayerArgs(42, Version.VF_DUB, 125), Routes.parsePlayer(r))
        assertNull(Routes.parsePlayer("match/42"))
        assertEquals("day?d=2026-10-29", Routes.day("2026-10-29"))
        assertEquals("day", Routes.day(null))
        assertEquals("match/7", Routes.match(7))
    }
}
