package app.basketland

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Recalage de la voix française sur un appareil lent (Fire TV) : la voix ne repart qu'après un délai. */
class DubLeadTest {
    /** Simule 30 s de lecture ; rend le nombre de recalages. [latency] : délai entre le recalage et le son. */
    private fun seeks(latency: Double, useLead: Boolean): Int {
        val chunk = DubChunk(0, 0.0, 600.0, "https://h/a", emptyList())
        val lead = DubLead()
        var audio = 9.0 // en retard d'une seconde
        var silentUntil = 0.0
        var n = 0
        for (tick in 0 until 120) {
            val t = tick * 0.25
            val video = 10.0 + t
            if (t >= silentUntil && tick > 0) audio += minOf(0.25, t - silentUntil)
            val playing = t >= silentUntil
            val settling = useLead && lead.settling((t * 1000).toLong(), playing, video - audio)
            val d = DubSync.decide(SyncInput(video, true, 1.0, listOf(chunk), 0, audio, true, listOf(chunk), settling))
            if (d is SyncDecision.Seek) {
                n++
                audio = d.offsetSec + if (useLead) lead.seconds else 0.0
                silentUntil = t + latency
                if (useLead) lead.sought((t * 1000).toLong())
            }
        }
        return n
    }

    @Test
    fun sansAvanceLaVoixEstRecaleeSansFin() = assertTrue(seeks(0.4, useLead = false) > 30)

    @Test
    fun avecAvanceDeuxRecalagesSuffisent() {
        for (l in listOf(0.05, 0.2, 0.4, 0.8)) assertTrue("latence $l : ${seeks(l, true)}", seeks(l, true) <= 3)
    }

    @Test
    fun avanceBornee() {
        val l = DubLead()
        l.sought(0)
        l.settling(100, true, 5.0)
        l.settling(1000, true, 5.0)
        assertEquals(DubLead.MAX, l.seconds, 1e-9)
    }
}
