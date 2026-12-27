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
import app.basketland.ui.player.PlayerScreen
import app.basketland.ui.theme.BasketlandTheme
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import okhttp3.mockwebserver.SocketPolicy
import okio.Buffer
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

/** Le lecteur entier sur un replay HLS (la moitié des matchs) : le choix de qualité vient du flux lui-même. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28], qualifiers = "w960dp-h540dp-land-television-xhdpi")
class PlayerScreenHlsTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val server = MockWebServer()
    private val paths = CopyOnWriteArrayList<String>()
    private val prefs = PlayerPrefs(InMemoryPrefs())

    @Before
    fun up() {
        val ctx = ApplicationProvider.getApplicationContext<Context>()
        shadowOf(ctx.packageManager).setSystemFeature("android.software.leanback", true)
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val p = request.path!!.also(paths::add)
                fun json(s: String) = MockResponse().setBody(s)
                return when {
                    p == "/api/pages/matchs/5" -> json("""{"has_video":true,"match":{"id":5,"away":{"abbr":"NY"},"home":{"abbr":"IND"},"video":{"available":true,"ok_id":"X","duration":7000,"kind":"hls","src":"/api/video/X/master.m3u8"}}}""")
                    p == "/api/video/X/master.m3u8" -> json(MASTER)
                    p.startsWith("/api/video/X/playlist.m3u8") -> json(PLAYLIST)
                    p.startsWith("/seg.ts") -> MockResponse().setBody(Buffer().write(javaClass.getResource("/hls/seg.mpegts")!!.readBytes()))
                    p == "/api/matches/5/subtitles" -> json("""{"commentary":{"status":"ready"}}""")
                    p == "/api/matches/5/dub" -> json("""{"status":"ready"}""")
                    else -> MockResponse().setSocketPolicy(SocketPolicy.NO_RESPONSE)
                }
            }
        }
        server.start()
        val api = Api(OkHttpClient(), server.url("/"))
        rule.setContent {
            BasketlandTheme { PlayerScreen(PlayerArgs(5, Version.VO, 100), api, ResumeStore(InMemoryPrefs()), prefs) {} }
        }
        rule.waitUntil(10_000) { step(); paths.any { it == "/api/video/X/master.m3u8" } }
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

    /** Avance jusqu'à ce que [text] soit à l'écran. */
    private fun await(text: String) = rule.waitUntil(20_000) { step(); Thread.sleep(20); shown(text) }

    @Test
    fun qualiteHlsChoisieALaTelecommande() {
        press(Key.Menu)
        await("720p")
        for (q in listOf("Qualité", "Auto", "480p", "360p")) assertTrue(q, shown(q))
        focused("VO")
        press(Key.DirectionDown)
        focused("Auto")
        press(Key.DirectionRight); press(Key.DirectionCenter)
        focused("720p")
        assertEquals(720, prefs.quality)
    }
}

/** Même forme que chez ok.ru : ni codecs, ni ordre particulier. */
private val MASTER = "#EXTM3U\n" + listOf(Triple("hd", 4574240, "1280x720"), Triple("sd", 2010347, "852x480"), Triple("lowest", 608576, "426x240"), Triple("low", 1158248, "640x360"))
    .joinToString("\n") { (q, b, r) -> "#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH=$b,QUALITY=$q,RESOLUTION=$r\n/api/video/X/playlist.m3u8?v=$q" }

private val PLAYLIST = "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-PLAYLIST-TYPE:VOD\n" +
    (0 until 300).joinToString("\n") { "#EXTINF:1.0,\n/seg.ts?n=$it" } + "\n#EXT-X-ENDLIST"
