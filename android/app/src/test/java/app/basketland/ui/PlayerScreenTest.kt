package app.basketland.ui

import android.content.Context
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.test.core.app.ApplicationProvider
import app.basketland.data.Api
import app.basketland.data.InMemoryPrefs
import app.basketland.data.PlayerPrefs
import app.basketland.data.ResumeStore
import app.basketland.player.SoundMode
import app.basketland.ui.player.PlayerScreen
import app.basketland.ui.theme.BasketlandTheme
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import okhttp3.mockwebserver.SocketPolicy
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.util.concurrent.CopyOnWriteArrayList

/** Le lecteur entier, à la télécommande ; la vidéo reste en chargement. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28], qualifiers = "w960dp-h540dp-land-television-xhdpi")
class PlayerScreenTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val server = MockWebServer()
    private val paths = CopyOnWriteArrayList<String>()
    private val prefs = PlayerPrefs(InMemoryPrefs())
    private var exits = 0

    @Before
    fun up() {
        val ctx = ApplicationProvider.getApplicationContext<Context>()
        shadowOf(ctx.packageManager).setSystemFeature("android.software.leanback", true)
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val p = request.path!!.also(paths::add)
                fun json(s: String) = MockResponse().setBody(s)
                return when {
                    p == "/api/pages/matchs/5" -> json("""{"has_video":true,"match":{"id":5,"away":{"abbr":"NY"},"home":{"abbr":"IND"},"video":{"available":true,"ok_id":"X","duration":7000,"kind":"mp4","src":"/api/video/X/file.mp4"}}}""")
                    p == "/api/video/X/qualities" -> json("""{"qualities":[{"name":"full","height":1080},{"name":"hd","height":720},{"name":"sd","height":480}],"default":"hd"}""")
                    p == "/api/matches/5/subtitles" -> json("""{"commentary":{"status":"ready"}}""")
                    p == "/api/matches/5/dub" -> json("""{"status":"ready"}""")
                    else -> MockResponse().setSocketPolicy(SocketPolicy.NO_RESPONSE)
                }
            }
        }
        server.start()
        val api = Api(OkHttpClient(), server.url("/"))
        rule.setContent {
            BasketlandTheme { PlayerScreen(PlayerArgs(5, Version.VO, 100), api, ResumeStore(InMemoryPrefs()), prefs) { exits++ } }
        }
        rule.waitUntil(10_000) { step(); paths.any { it.startsWith("/api/video/X/file.mp4") } }
    }

    @After fun down() = server.shutdown()

    /** Avance l'horloge de l'écran et celle du système. */
    private fun step(ms: Long = 250) {
        SystemClock.setCurrentTimeMillis(SystemClock.uptimeMillis() + ms)
        rule.mainClock.advanceTimeBy(ms)
        rule.waitForIdle()
    }

    private fun press(k: Key) {
        rule.onRoot().performKeyInput { pressKey(k) }
        step()
    }

    private fun shown(text: String) = rule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()
    private fun focused(text: String) = rule.onNode(isFocused().and(hasText(text).or(hasAnyDescendant(hasText(text))))).assertIsFocused()
    private fun back() { rule.runOnUiThread { rule.activity.onBackPressedDispatcher.onBackPressed() }; step() }

    @Test
    fun okMetEnPauseEtMontreLesCommandes() {
        press(Key.DirectionCenter)
        focused("Lecture")
        rule.onNodeWithText("KNICKS – PACERS").assertIsDisplayed()
        press(Key.DirectionCenter)
        focused("Pause")
    }

    @Test
    fun gaucheDroiteSautentSansOuvrirLesCommandes() {
        press(Key.DirectionRight)
        assertTrue("barre de temps", shown("1:50"))
        assertTrue("pas de boutons", !shown("Réglages"))
    }

    @Test
    fun reglagesCompletsEtChoixAppliques() {
        press(Key.Menu)
        for (t in listOf("Version", "Qualité", "Vitesse", "1080p", "VF sous-titrée")) assertTrue(t, shown(t))
        focused("VO")
        press(Key.DirectionRight); press(Key.DirectionCenter)
        assertEquals(Version.VF_SUBS, prefs.version)
        for (t in listOf("Taille des sous-titres", "Position des sous-titres", "Décalage des sous-titres")) assertTrue(t, shown(t))
        focused("VF sous-titrée")
        press(Key.DirectionRight); press(Key.DirectionCenter)
        assertEquals(Version.VF_DUB, prefs.version)
        assertTrue(shown("Son de la salle"))
        focused("VF doublée")
    }

    @Test
    fun qualiteMp4RelanceAvecLeBonFlux() {
        press(Key.Menu); press(Key.DirectionDown)
        press(Key.DirectionLeft); press(Key.DirectionLeft); press(Key.DirectionCenter)
        assertEquals(1080, prefs.quality)
        rule.waitUntil(5_000) { step(); paths.contains("/api/video/X/file.mp4?q=full") }
    }

    @Test
    fun sonAuChoixEtVoixHdSeulementEnVfDoublee() {
        press(Key.Menu)
        for (t in listOf("Son", "Film", "Neutre")) assertTrue(t, shown(t))
        assertTrue("sans voix française, pas de voix HD", !shown("Voix HD"))
        press(Key.DirectionRight); press(Key.DirectionRight); press(Key.DirectionCenter)
        assertEquals(Version.VF_DUB, prefs.version)
        assertTrue(shown("Voix HD"))
        assertEquals("comme un navigateur, sans réglage", SoundMode.HD_VOICE, prefs.sound)
        // Version, Son de la salle, Qualité, Son.
        repeat(3) { press(Key.DirectionDown) }
        focused("Voix HD")
        press(Key.DirectionLeft); press(Key.DirectionCenter)
        assertEquals(SoundMode.NEUTRAL, prefs.sound)
    }

    @Test
    fun retourFermeUnNiveauALaFois() {
        press(Key.Menu)
        back()
        assertTrue("commandes", shown("Pause") && !shown("Vitesse"))
        back()
        assertTrue("image seule", !shown("Pause"))
        assertEquals(0, exits)
        back()
        assertEquals(1, exits)
    }
}
