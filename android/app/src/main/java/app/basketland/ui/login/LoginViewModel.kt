package app.basketland.ui.login

import app.basketland.data.ApiResult
import app.basketland.data.DeviceAuth
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

sealed interface LoginState {
    data object Starting : LoginState
    data class Code(val userCode: String, val url: String) : LoginState
    data object Done : LoginState
    data class Error(val message: String) : LoginState
}

/**
 * Connexion par code : demande un code au serveur, l'affiche, puis sonde toutes les
 * `max(2, interval)` s jusqu'à l'approbation ; un code expiré est remplacé par un nouveau.
 */
class LoginViewModel(
    private val auth: DeviceAuth,
    private val deviceName: String,
    private val url: String,
    private val scope: CoroutineScope,
) {
    private val _state = MutableStateFlow<LoginState>(LoginState.Starting)
    val state: StateFlow<LoginState> = _state
    private var job: Job? = null

    fun start() {
        job?.cancel()
        _state.value = LoginState.Starting
        job = scope.launch { run() }
    }

    fun retry() = start()

    fun cancel() {
        job?.cancel()
    }

    private suspend fun run() {
        while (true) {
            val started = when (val r = auth.deviceStart(deviceName)) {
                is ApiResult.Ok -> r.value
                is ApiResult.Failed -> { _state.value = LoginState.Error(r.message); return }
                ApiResult.Unauthorized -> { _state.value = LoginState.Error("Connexion refusée"); return }
            }
            _state.value = LoginState.Code(started.userCode, url)
            val stepMs = maxOf(2, started.interval) * 1000L
            var waited = 0L
            var expired = false
            while (!expired) {
                delay(stepMs)
                waited += stepMs
                when ((auth.devicePoll(started.deviceCode) as? ApiResult.Ok)?.value) {
                    "approved" -> { _state.value = LoginState.Done; return }
                    "expired" -> expired = true
                    // "pending" ou panne passagère : on continue jusqu'à l'expiration du code.
                    else -> if (waited >= started.expiresIn * 1000L) expired = true
                }
            }
        }
    }
}
