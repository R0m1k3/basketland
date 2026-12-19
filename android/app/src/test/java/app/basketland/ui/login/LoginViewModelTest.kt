package app.basketland.ui.login

import app.basketland.data.Api
import app.basketland.data.ApiResult
import app.basketland.data.DeviceAuth
import app.basketland.data.DeviceStart
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class LoginViewModelTest {
    private class Fake(
        val starts: MutableList<ApiResult<DeviceStart>>,
        val polls: MutableList<String>,
    ) : DeviceAuth {
        var startCount = 0
        var pollCount = 0
        override suspend fun deviceStart(name: String): ApiResult<DeviceStart> {
            startCount++
            return starts.removeAt(0)
        }
        override suspend fun devicePoll(code: String): ApiResult<String> {
            pollCount++
            return ApiResult.Ok(polls.removeAt(0))
        }
    }

    private fun code(interval: Int = 3) = ApiResult.Ok(DeviceStart("dc", "ABCD-EFGH", 600, interval))
    private fun TestScope.vm(f: Fake) = LoginViewModel(f, "Fire TV", "land.vonrodbox.eu/appareil", this)

    @Test
    fun showsCodeThenDone() = runTest {
        val f = Fake(mutableListOf(code()), mutableListOf("pending", "approved"))
        val vm = vm(f)
        vm.start()
        runCurrent()
        assertEquals(LoginState.Code("ABCD-EFGH", "land.vonrodbox.eu/appareil"), vm.state.value)
        advanceUntilIdle()
        assertEquals(LoginState.Done, vm.state.value)
    }

    @Test
    fun pollsAtServerInterval() = runTest {
        val f = Fake(mutableListOf(code(interval = 5)), mutableListOf("pending", "pending", "approved"))
        vm(f).start()
        advanceTimeBy(4_900)
        assertEquals(0, f.pollCount)
        advanceTimeBy(200)
        assertEquals(1, f.pollCount)
        advanceUntilIdle()
    }

    @Test
    fun expiredRestarts() = runTest {
        val f = Fake(mutableListOf(code(), code()), mutableListOf("expired", "approved"))
        val vm = vm(f)
        vm.start()
        advanceUntilIdle()
        assertEquals(2, f.startCount)
        assertEquals(LoginState.Done, vm.state.value)
    }

    @Test
    fun tooManyAttempts() = runTest {
        val f = Fake(mutableListOf(ApiResult.Failed(Api.TOO_MANY)), mutableListOf())
        val vm = vm(f)
        vm.start()
        advanceUntilIdle()
        assertEquals(LoginState.Error("Trop d'essais, réessayez dans quelques minutes"), vm.state.value)
    }
}
