package app.basketland.ui

import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import app.basketland.data.Api
import app.basketland.data.PlayerPrefs
import app.basketland.data.ResumeStore
import app.basketland.ui.match.MatchScreen
import app.basketland.ui.match.MatchViewModel
import app.basketland.ui.player.PlayerScreen
import app.basketland.ui.common.PageLoader
import app.basketland.ui.euroleague.EuroleagueScreen
import app.basketland.ui.standings.StandingsScreen
import app.basketland.ui.day.DayScreen
import app.basketland.ui.day.DayViewModel
import app.basketland.ui.home.HomeScreen
import app.basketland.ui.home.HomeViewModel

/** Écrans réels de l'appli, branchés sur l'API. */
fun appScreens(api: Api, resume: ResumeStore, prefs: PlayerPrefs) = Screens(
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
    match = { nav, id ->
        val scope = rememberCoroutineScope()
        val vm = remember(id) { MatchViewModel(id, api::match, api::subtitlesStatus, api::dubStatus, scope) }
        MatchScreen(vm, api::absolute, resume.get(id), prefs) { v, start -> nav.navigate(Routes.player(id, v, start)) }
    },
    player = { nav, a -> PlayerScreen(a, api, resume, prefs) { nav.popBackStack() } },
    standings = {
        val scope = rememberCoroutineScope()
        StandingsScreen(remember { PageLoader(api::standings, scope) }, api::absolute)
    },
    euroleague = {
        val scope = rememberCoroutineScope()
        EuroleagueScreen(remember { PageLoader(api::euroleague, scope) })
    },
)
