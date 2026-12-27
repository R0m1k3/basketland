package app.basketland.ui

import android.content.Context
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import androidx.tv.material3.LocalContentColor
import app.basketland.data.MatchDto
import app.basketland.data.Team
import app.basketland.ui.common.endPadding
import app.basketland.ui.home.HomeRow
import app.basketland.ui.home.MatchRow
import app.basketland.ui.theme.BasketlandTheme
import app.basketland.ui.theme.Palette
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.graphics.Color
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** Écran de TV simulé (1080p, télécommande) : aucune carte coupée à gauche, texte jamais noir. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28], qualifiers = "w960dp-h540dp-land-television-xhdpi")
class CardLayoutTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Before
    fun tv() {
        val ctx = ApplicationProvider.getApplicationContext<Context>()
        shadowOf(ctx.packageManager).setSystemFeature("android.software.leanback", true)
    }

    @Test
    fun aucuneCarteCoupeeAGauche() {
        val games = (1..9).map { MatchDto(it, away = Team("OKC", "Oklahoma City Thunder"), home = Team("LAC", "LA Clippers")) }
        val first = FocusRequester()
        rule.setContent { BasketlandTheme { Box(Modifier.size(880.dp, 400.dp)) { MatchRow(HomeRow("Replays", games), { it }, "Replays/1", first) {} } } }
        rule.runOnIdle { first.requestFocus() }
        rule.waitForIdle()
        repeat(games.size) { step ->
            val cards = rule.onAllNodesWithTag("carte-match")
            for (i in 0 until cards.fetchSemanticsNodes().size) {
                val b = cards[i].getUnclippedBoundsInRoot()
                // Entièrement sortie à gauche, ou entièrement visible (agrandissement du focus compris).
                assertTrue("appui $step, carte $i : ${b.left} … ${b.right}", b.right <= 1.dp || b.left >= 6.dp)
            }
            rule.onRoot().performKeyInput { pressKey(Key.DirectionRight) }
            rule.waitForIdle()
        }
    }

    @Test
    fun margeDeFinCaleeSurLesCartes() {
        // 880 dp : trois cartes de 256 et leurs écarts, le reste en marge de fin.
        assertEquals(40.dp, endPadding(880.dp, 256.dp))
    }

    @Test
    fun texteClairParDefaut() {
        var c = Color.Unspecified
        rule.setContent { BasketlandTheme { c = LocalContentColor.current } }
        rule.waitForIdle()
        assertEquals(Palette.text, c)
    }
}
