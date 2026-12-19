package app.basketland.ui.day

import app.basketland.data.ApiResult
import app.basketland.data.DayPage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

/** Calendrier jour par jour : jour demandé (null = jour par défaut du serveur), puis précédent / suivant. */
class DayViewModel(
    private val load: suspend (String?) -> ApiResult<DayPage>,
    initial: String?,
    private val scope: CoroutineScope,
) {
    private val _state = MutableStateFlow<ApiResult<DayPage>?>(null)
    val state: StateFlow<ApiResult<DayPage>?> = _state
    private var current: String? = initial

    init { reload() }

    fun reload() = go(current)

    fun next() = loaded()?.day?.next?.let { go(it) }

    fun previous() = loaded()?.day?.prev?.let { go(it) }

    private fun loaded() = (_state.value as? ApiResult.Ok)?.value

    private fun go(d: String?) {
        current = d
        _state.value = null
        scope.launch { _state.value = load(d) }
    }
}
