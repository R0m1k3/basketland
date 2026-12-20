package app.basketland.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ResumeStoreTest {
    @Test
    fun keepsMiddleDropsEdges() {
        val s = ResumeStore(InMemoryPrefs())
        s.set(1, 600, null)
        assertEquals(600L, s.get(1))
        s.set(1, 20, null)
        assertNull(s.get(1))
        s.set(2, 2950, 3000)
        assertNull(s.get(2))
        s.set(2, 1200, 3000)
        assertEquals(1200L, s.get(2))
        assertNull(s.get(3))
    }
}
