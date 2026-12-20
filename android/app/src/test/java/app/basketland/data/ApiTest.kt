package app.basketland.data

import kotlinx.coroutines.flow.first
import kotlinx.coroutines.async
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class ApiTest {
    private val server = MockWebServer()
    private val prefs = InMemoryPrefs()

    @Before fun up() = server.start()
    @After fun down() = server.shutdown()

    private fun api(jar: PersistentCookieJar = PersistentCookieJar(prefs)): Api {
        val base = server.url("/")
        return Api(buildClient(base, jar, "test"), base)
    }

    @Test
    fun cookieSurvivesNewJar() = runTest {
        server.enqueue(MockResponse().setBody("""{"status":"approved"}""")
            .addHeader("Set-Cookie", "bl_session=abc; Path=/; Max-Age=2592000; HttpOnly"))
        server.enqueue(MockResponse().setBody("""{"conferences":[]}"""))
        api().devicePoll("dc")
        server.takeRequest()
        val fresh = PersistentCookieJar(prefs)
        assertTrue(fresh.hasSession())
        api(fresh).standings()
        assertEquals("bl_session=abc", server.takeRequest().getHeader("Cookie"))
    }

    @Test
    fun postSendsOriginAndJson() = runTest {
        server.enqueue(MockResponse().setResponseCode(204))
        api().watching(7, 42)
        val r = server.takeRequest()
        assertEquals("POST", r.method)
        assertEquals("/api/matches/7/watching", r.path)
        assertTrue(r.getHeader("Content-Type")!!.startsWith("application/json"))
        assertEquals(server.url("/").toString().trimEnd('/'), r.getHeader("Origin"))
        assertEquals("""{"t":42}""", r.body.readUtf8())
    }

    @Test
    fun unauthorizedEmitsEvent() = runBlocking {
        val got = async(Dispatchers.Unconfined) { withTimeoutOrNull(2000) { AuthEvents.unauthorized.first() } }
        server.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":"non connecté"}"""))
        val r = api().home()
        assertEquals(ApiResult.Unauthorized, r)
        assertEquals(Unit, got.await())
    }

    @Test
    fun networkErrorIsNotUnauthorized() = runBlocking {
        val got = async(Dispatchers.Unconfined) { withTimeoutOrNull(500) { AuthEvents.unauthorized.first() } }
        val a = api()
        server.shutdown()
        val r = a.home()
        assertTrue(r is ApiResult.Failed)
        assertNull(got.await())
    }

    @Test
    fun neverSendsSpoilerCookie() = runTest {
        prefs.edit().putString("cookie:bl_spoilers", "bl_spoilers=hide").apply()
        server.enqueue(MockResponse().setBody("""{"conferences":[]}"""))
        api().standings()
        val c = server.takeRequest().getHeader("Cookie")
        assertFalse(c?.contains("bl_spoilers") ?: false)
    }
}
