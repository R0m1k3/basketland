package app.basketland.ui

import android.os.Build
import androidx.compose.foundation.background
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.navArgument
import androidx.tv.material3.Icon
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.NavigationDrawer
import androidx.tv.material3.NavigationDrawerItem
import androidx.tv.material3.NavigationDrawerItemDefaults
import androidx.tv.material3.Text
import app.basketland.data.Api
import app.basketland.data.AuthEvents
import app.basketland.data.PersistentCookieJar
import app.basketland.ui.common.CenterMessage
import app.basketland.ui.login.LoginScreen
import app.basketland.ui.login.LoginViewModel
import app.basketland.ui.theme.Icons
import app.basketland.ui.theme.Palette
import app.basketland.ui.update.UpdateScreen
import app.basketland.update.Updater
import app.basketland.update.release

/** Dépendances de l'appli, créées une fois par [app.basketland.MainActivity]. */
class AppGraph(val api: Api, val jar: PersistentCookieJar, val screens: Screens, val updater: Updater)

/** Écrans branchés sur la navigation (remplis au fil des tâches ; provisoires sinon). */
class Screens(
    val home: @Composable (NavHostController) -> Unit = { CenterMessage("Accueil") },
    val day: @Composable (NavHostController, String?) -> Unit = { _, _ -> CenterMessage("Calendrier") },
    val match: @Composable (NavHostController, Int) -> Unit = { _, _ -> CenterMessage("Match") },
    val player: @Composable (NavHostController, PlayerArgs) -> Unit = { _, _ -> CenterMessage("Lecteur") },
    val standings: @Composable (NavHostController) -> Unit = { CenterMessage("Classement") },
    val euroleague: @Composable (NavHostController) -> Unit = { CenterMessage("Euroleague") },
)

private data class DrawerEntry(val label: String, val route: String, val icon: ImageVector)

private val ENTRIES = listOf(
    DrawerEntry("Accueil", Routes.HOME, Icons.Home),
    DrawerEntry("Calendrier", "day", Icons.Calendar),
    DrawerEntry("Classement", Routes.STANDINGS, Icons.Standings),
    DrawerEntry("Euroleague", Routes.EUROLEAGUE, Icons.Globe),
)

/** Vide la pile et ouvre [route]. */
fun NavHostController.goRoot(route: String) = navigate(route) { popUpTo(0) { inclusive = true } }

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
    val update by graph.updater.state.collectAsState()
    val prompt by graph.updater.prompt.collectAsState()
    // Nouvelle version : proposée à l'accueil ou à la connexion, jamais pendant un match.
    LaunchedEffect(prompt, route) {
        if (prompt && (route == Routes.HOME || route == Routes.LOGIN)) {
            graph.updater.prompted()
            nav.navigate(Routes.UPDATE)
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
            composable(Routes.UPDATE) {
                UpdateScreen(graph.updater) {
                    if (!nav.popBackStack()) nav.goRoot(if (graph.jar.hasSession()) Routes.HOME else Routes.LOGIN)
                }
            }
        }
    }
    if (route == null || route == Routes.LOGIN || route == Routes.PLAYER) {
        host()
        return
    }
    @Composable
    fun itemColors(idle: Color) = NavigationDrawerItemDefaults.colors(
        contentColor = idle,
        inactiveContentColor = idle,
        focusedContainerColor = Palette.flame,
        focusedContentColor = Palette.bg,
        selectedContainerColor = Palette.ink700,
        selectedContentColor = Palette.text,
        focusedSelectedContainerColor = Palette.flame,
        focusedSelectedContentColor = Palette.bg,
        pressedContainerColor = Palette.flame,
        pressedContentColor = Palette.bg,
        pressedSelectedContainerColor = Palette.flame,
        pressedSelectedContentColor = Palette.bg,
    )
    val colors = itemColors(Palette.dim)
    // Une version attend : son entrée reste orange, même menu fermé.
    val waiting = itemColors(Palette.flame)
    val current = route.substringBefore('?').substringBefore('/')
    val landing = ENTRIES.firstOrNull { it.route == current }?.route ?: Routes.HOME
    val here = remember { FocusRequester() }
    NavigationDrawer(
        drawerContent = {
            Column(
                // « Gauche » arrive sur la page ouverte, pas sur l'entrée à la même hauteur.
                Modifier.focusProperties { onEnter = { here.requestFocus() } }.focusGroup().fillMaxHeight().background(Palette.ink900).padding(horizontal = 12.dp, vertical = 28.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                ENTRIES.forEach { e ->
                    NavigationDrawerItem(
                        selected = current == e.route,
                        onClick = { nav.goRoot(e.route) },
                        modifier = if (e.route == landing) Modifier.focusRequester(here) else Modifier,
                        leadingContent = { Icon(e.icon, e.label) },
                        colors = colors,
                    ) { Text(e.label, style = MaterialTheme.typography.labelLarge) }
                }
                Spacer(Modifier.weight(1f))
                val fresh = update.release
                NavigationDrawerItem(
                    selected = route == Routes.UPDATE,
                    onClick = { nav.navigate(Routes.UPDATE) { launchSingleTop = true } },
                    leadingContent = { Icon(Icons.Download, "Mise à jour") },
                    colors = if (fresh != null) waiting else colors,
                ) { Text(if (fresh != null) "Version ${fresh.version}" else "Mise à jour", style = MaterialTheme.typography.labelLarge) }
                NavigationDrawerItem(
                    selected = false,
                    onClick = { graph.jar.clear(); nav.goRoot(Routes.LOGIN) },
                    leadingContent = { Icon(Icons.Logout, "Déconnexion") },
                    colors = colors,
                ) { Text("Déconnexion", style = MaterialTheme.typography.labelLarge) }
            }
        },
    ) { host() }
}
