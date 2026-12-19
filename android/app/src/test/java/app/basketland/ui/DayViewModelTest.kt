package app.basketland.ui

import app.basketland.data.ApiResult
import app.basketland.data.Day
import app.basketland.data.DayPage
import app.basketland.ui.day.DayViewModel
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

class DayViewModelTest {
    @Test
    fun nextUsesServerNext() = runTest {
        val asked = mutableListOf<String?>()
        val vm = DayViewModel({ d ->
            asked += d
            ApiResult.Ok(DayPage(selected = d ?: "2026-10-29", day = Day(prev = "2026-10-28", next = "2026-10-31")))
        }, null, this)
        advanceUntilIdle()
        vm.next()
        advanceUntilIdle()
        assertEquals(listOf(null, "2026-10-31"), asked)
        vm.previous()
        advanceUntilIdle()
        assertEquals("2026-10-28", asked.last())
    }

    @Test
    fun emptyDayState() = runTest {
        val vm = DayViewModel({ ApiResult.Ok(DayPage(selected = "2026-07-01", day = Day())) }, "2026-07-01", this)
        advanceUntilIdle()
        val v = (vm.state.value as ApiResult.Ok).value
        assertEquals(0, v.day!!.games.size)
    }
}
