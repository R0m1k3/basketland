package app.basketland.ui.match

import app.basketland.data.ApiResult
import app.basketland.data.DubStatus
import app.basketland.data.MatchPage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

data class MatchView(val page: MatchPage, val versions: List<VersionOption>)

/** Fiche : la page du match, puis l'état de la VF et du doublage (une panne là = version absente). */
class MatchViewModel(
    private val id: Int,
    private val loadMatch: suspend (Int) -> ApiResult<MatchPage>,
    private val loadSubtitles: suspend (Int) -> ApiResult<String>,
    private val loadDub: suspend (Int) -> ApiResult<DubStatus>,
    private val scope: CoroutineScope,
) {
    private val _state = MutableStateFlow<ApiResult<MatchView>?>(null)
    val state: StateFlow<ApiResult<MatchView>?> = _state

    init { reload() }

    fun reload() {
        _state.value = null
        scope.launch {
            _state.value = when (val r = loadMatch(id)) {
                is ApiResult.Ok -> {
                    val page = r.value
                    if (!page.hasVideo) {
                        ApiResult.Ok(MatchView(page, emptyList()))
                    } else {
                        val subs = async { (loadSubtitles(id) as? ApiResult.Ok)?.value ?: "none" }
                        val dub = async { (loadDub(id) as? ApiResult.Ok)?.value ?: DubStatus() }
                        val d = dub.await()
                        ApiResult.Ok(MatchView(page, versions(true, subs.await(), d.status, d.pct)))
                    }
                }
                is ApiResult.Failed -> r
                ApiResult.Unauthorized -> ApiResult.Unauthorized
            }
        }
    }
}
