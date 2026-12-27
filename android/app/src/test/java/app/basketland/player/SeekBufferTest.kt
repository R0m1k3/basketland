package app.basketland.player

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SeekBufferTest {
    @Test
    fun appuisRapidesUnSeulSaut() {
        val b = SeekBuffer()
        assertEquals(110L, b.add(10, 100, 7000, nowMs = 0))
        // La position lue n'a pas encore bougé : on part de la cible, pas de la lecture.
        assertEquals(120L, b.add(10, 100, 7000, nowMs = 150))
        assertEquals(130L, b.add(10, 101, 7000, nowMs = 300))
        assertNull("trop tôt", b.due(nowMs = 500))
        assertEquals(130L, b.due(nowMs = 300 + SeekBuffer.SETTLE_MS))
        assertNull("un seul saut", b.due(nowMs = 5000))
    }

    @Test
    fun borneAuDebutEtALaFin() {
        assertEquals(0L, SeekBuffer().add(-60, 20, 7000, 0))
        assertEquals(6995L, SeekBuffer().add(60, 6990, 7000, 0))
        assertEquals("durée inconnue", 7050L, SeekBuffer().add(60, 6990, null, 0))
    }

    @Test
    fun appuiLongDePlusEnPlusVite() {
        assertEquals(listOf(10, 10, 30, 30, 60), listOf(0, 5, 6, 15, 16).map { SeekBuffer.step(it) })
    }
}
