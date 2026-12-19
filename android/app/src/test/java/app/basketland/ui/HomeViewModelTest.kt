package app.basketland.ui

import app.basketland.data.ApiResult
import app.basketland.data.HomePage
import app.basketland.ui.home.HomeViewModel
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeViewModelTest {
    @Test
    fun homeErrorThenRetry() = runTest {
        val answers = mutableListOf<ApiResult<HomePage>>(ApiResult.Failed("Erreur du serveur (500)"), ApiResult.Ok(HomePage(today = "2026-10-29")))
        val vm = HomeViewModel({ answers.removeAt(0) }, this)
        advanceUntilIdle()
        assertTrue(vm.state.value is ApiResult.Failed)
        vm.reload()
        advanceUntilIdle()
        assertEquals(ApiResult.Ok(HomePage(today = "2026-10-29")), vm.state.value)
    }
}
