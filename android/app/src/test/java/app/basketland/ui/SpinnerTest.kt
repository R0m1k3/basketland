package app.basketland.ui

import app.basketland.ui.common.spinnerAngle
import org.junit.Assert.assertEquals
import org.junit.Test

class SpinnerTest {
    @Test
    fun unTourPuisRecommence() {
        assertEquals(0f, spinnerAngle(0), 0.01f)
        assertEquals(180f, spinnerAngle(450), 0.01f)
        assertEquals(180f, spinnerAngle(900_000_450), 0.01f)
    }
}
