package app.basketland.ui.common

import app.basketland.data.ApiResult
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

/** Page en lecture seule : chargée au départ et sur « Réessayer ». */
class PageLoader<T>(private val load: suspend () -> ApiResult<T>, private val scope: CoroutineScope) {
    private val _state = MutableStateFlow<ApiResult<T>?>(null)
    val state: StateFlow<ApiResult<T>?> = _state

    init { reload() }

    fun reload() {
        _state.value = null
        scope.launch { _state.value = load() }
    }
}
