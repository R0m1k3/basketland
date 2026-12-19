package app.basketland.ui

import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import app.basketland.data.Api
import app.basketland.ui.day.DayScreen
import app.basketland.ui.day.DayViewModel
import app.basketland.ui.home.HomeScreen
import app.basketland.ui.home.HomeViewModel

/** Écrans réels de l'appli, branchés sur l'API. */
fun appScreens(api: Api) = Screens(
    home = { nav ->
        val scope = rememberCoroutineScope()
        val vm = remember { HomeViewModel(api::home, scope) }
        HomeScreen(vm, api::absolute) { nav.navigate(Routes.match(it)) }
    },
    day = { nav, d ->
        val scope = rememberCoroutineScope()
        val vm = remember(d) { DayViewModel(api::day, d, scope) }
        DayScreen(vm, api::absolute) { nav.navigate(Routes.match(it)) }
    },
)
