package app.basketland.ui.home

import app.basketland.data.ApiResult
import app.basketland.data.HomePage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

/** Accueil : charge la page au départ et sur « Réessayer ». */
class HomeViewModel(private val load: suspend () -> ApiResult<HomePage>, private val scope: CoroutineScope) {
    private val _state = MutableStateFlow<ApiResult<HomePage>?>(null)
    val state: StateFlow<ApiResult<HomePage>?> = _state

    init { reload() }

    fun reload() {
        _state.value = null
        scope.launch { _state.value = load() }
    }
}
