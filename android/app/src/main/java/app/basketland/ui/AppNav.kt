package app.basketland.ui

import android.os.Build
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.navArgument
import androidx.tv.material3.ExperimentalTvMaterial3Api
import androidx.tv.material3.NavigationDrawer
import androidx.tv.material3.NavigationDrawerItem
import androidx.tv.material3.Text
import app.basketland.data.Api
import app.basketland.data.AuthEvents
import app.basketland.data.PersistentCookieJar
import app.basketland.ui.common.CenterMessage
import app.basketland.ui.login.LoginScreen
import app.basketland.ui.login.LoginViewModel

/** Dépendances de l'appli, créées une fois par [app.basketland.MainActivity]. */
class AppGraph(val api: Api, val jar: PersistentCookieJar, val screens: Screens)

/** Écrans branchés sur la navigation (remplis au fil des tâches ; provisoires sinon). */
class Screens(
    val home: @Composable (NavHostController) -> Unit = { CenterMessage("Accueil") },
    val day: @Composable (NavHostController, String?) -> Unit = { _, _ -> CenterMessage("Calendrier") },
    val match: @Composable (NavHostController, Int) -> Unit = { _, _ -> CenterMessage("Match") },
    val player: @Composable (NavHostController, PlayerArgs) -> Unit = { _, _ -> CenterMessage("Lecteur") },
    val standings: @Composable (NavHostController) -> Unit = { CenterMessage("Classement") },
    val euroleague: @Composable (NavHostController) -> Unit = { CenterMessage("Euroleague") },
)

private data class DrawerEntry(val label: String, val route: String, val glyph: String)

private val ENTRIES = listOf(
    DrawerEntry("Accueil", Routes.HOME, "⌂"),
    DrawerEntry("Calendrier", "day", "▦"),
    DrawerEntry("Classement", Routes.STANDINGS, "≡"),
    DrawerEntry("Euroleague", Routes.EUROLEAGUE, "★"),
)

/** Vide la pile et ouvre [route]. */
fun NavHostController.goRoot(route: String) = navigate(route) { popUpTo(0) { inclusive = true } }

@OptIn(ExperimentalTvMaterial3Api::class)
@Composable
fun AppNav(graph: AppGraph) {
    val nav = rememberNavController()
    val entry by nav.currentBackStackEntryAsState()
    val route = entry?.destination?.route
    LaunchedEffect(Unit) {
        AuthEvents.unauthorized.collect {
            graph.jar.clear()
            if (nav.currentDestination?.route != Routes.LOGIN) nav.goRoot(Routes.LOGIN)
        }
    }
    val host: @Composable () -> Unit = {
        NavHost(nav, startDestination = if (graph.jar.hasSession()) Routes.HOME else Routes.LOGIN) {
            composable(Routes.LOGIN) {
                val scope = rememberCoroutineScope()
                val vm = remember { LoginViewModel(graph.api, "Fire TV " + Build.MODEL, graph.api.deviceUrl, scope) }
                LoginScreen(vm) { nav.goRoot(Routes.HOME) }
            }
            composable(Routes.HOME) { graph.screens.home(nav) }
            composable(Routes.DAY, arguments = listOf(navArgument("d") { type = NavType.StringType; nullable = true })) {
                graph.screens.day(nav, it.arguments?.getString("d"))
            }
            composable(Routes.MATCH, arguments = listOf(navArgument("id") { type = NavType.IntType })) {
                graph.screens.match(nav, it.arguments!!.getInt("id"))
            }
            composable(
                Routes.PLAYER,
                arguments = listOf(
                    navArgument("id") { type = NavType.IntType },
                    navArgument("version") { type = NavType.StringType },
                    navArgument("start") { type = NavType.LongType },
                ),
            ) {
                val a = it.arguments!!
                graph.screens.player(nav, PlayerArgs(a.getInt("id"), Version.valueOf(a.getString("version")!!), a.getLong("start")))
            }
            composable(Routes.STANDINGS) { graph.screens.standings(nav) }
            composable(Routes.EUROLEAGUE) { graph.screens.euroleague(nav) }
        }
    }
    if (route == null || route == Routes.LOGIN || route == Routes.PLAYER) {
        host()
        return
    }
    NavigationDrawer(
        drawerContent = {
            Column(Modifier.fillMaxHeight().padding(12.dp)) {
                ENTRIES.forEach { e ->
                    NavigationDrawerItem(
                        selected = route.substringBefore('?').substringBefore('/') == e.route,
                        onClick = { nav.goRoot(e.route) },
                        leadingContent = { Text(e.glyph) },
                    ) { Text(e.label) }
                }
                NavigationDrawerItem(
                    selected = false,
                    onClick = { graph.jar.clear(); nav.goRoot(Routes.LOGIN) },
                    leadingContent = { Text("⏻") },
                ) { Text("Déconnexion") }
            }
        },
    ) { host() }
}
