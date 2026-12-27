package app.basketland.ui

import android.content.Context
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.test.core.app.ApplicationProvider
import app.basketland.data.ApiResult
import app.basketland.data.DayGroup
import app.basketland.data.HomePage
import app.basketland.data.MatchDto
import app.basketland.data.Team
import app.basketland.ui.home.HomeScreen
import app.basketland.ui.home.HomeViewModel
import app.basketland.ui.theme.BasketlandTheme
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** Accueil à la télécommande : le tableau suit la carte, et le retour retrouve la carte ouverte. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28], qualifiers = "w960dp-h540dp-land-television-xhdpi")
class HomeScreenTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Before
    fun tv() {
        val ctx = ApplicationProvider.getApplicationContext<Context>()
        shadowOf(ctx.packageManager).setSystemFeature("android.software.leanback", true)
    }

    private fun game(id: Int, away: String, home: String) = MatchDto(id, away = Team(away), home = Team(home), dayParis = "2026-12-28", timeParis = "0$id:00")

    private fun press(k: Key) {
        rule.onRoot().performKeyInput { pressKey(k) }
        rule.waitForIdle()
    }

    @Test
    fun tableauEtRetourSuiventLaCarte() {
        val page = HomePage(
            today = "2026-12-27",
            replays = listOf(game(1, "OKC", "LAC"), game(2, "POR", "SAC")),
            days = listOf(DayGroup("2026-12-28", listOf(game(3, "BOS", "NY"), game(4, "MIA", "CHI")))),
        )
        val opened = mutableListOf<Int>()
        var visible by mutableStateOf(true)
        rule.setContent {
            val holder = rememberSaveableStateHolder()
            BasketlandTheme {
                Box(Modifier.fillMaxSize()) {
                    if (visible) holder.SaveableStateProvider("accueil") {
                        HomeScreen(HomeViewModel({ ApiResult.Ok(page) }, CoroutineScope(Dispatchers.Unconfined)), { it }) { opened += it }
                    }
                }
            }
        }
        rule.waitForIdle()
        // La ville n'est écrite que dans le tableau.
        rule.onAllNodesWithText("Oklahoma City").assertCountEquals(1)
        press(Key.DirectionDown)
        press(Key.DirectionRight)
        rule.onAllNodesWithText("Oklahoma City").assertCountEquals(0)
        rule.onAllNodesWithText("Miami").assertCountEquals(1)
        press(Key.DirectionCenter)
        assertEquals(listOf(4), opened)

        visible = false
        rule.waitForIdle()
        visible = true
        rule.waitForIdle()
        assertEquals(1, rule.onAllNodes(isFocused()).fetchSemanticsNodes().size)
        rule.onAllNodesWithText("Miami").assertCountEquals(1)
        press(Key.DirectionCenter)
        assertEquals(listOf(4, 4), opened)
    }
}
