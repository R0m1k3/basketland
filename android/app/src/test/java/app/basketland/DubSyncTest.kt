package app.basketland

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DubSyncTest {
    private fun chunk(idx: Int, start: Double, end: Double, vararg speech: Pair<Double, Double>) =
        DubChunk(idx, start, end, "https://s/c$idx.m4a", speech.map { doubleArrayOf(it.first, it.second) })

    private val c0 = chunk(0, 0.0, 120.0)
    private val c1 = chunk(1, 120.0, 240.0)
    private val c3 = chunk(3, 360.0, 480.0)
    private val all = listOf(c0, c1, c3)

    private fun input(
        t: Double,
        playing: Boolean = true,
        speed: Double = 1.0,
        chunks: List<DubChunk> = all,
        audioIdx: Int? = null,
        audioSec: Double? = null,
        ready: Boolean = true,
    ) = SyncInput(t, playing, speed, chunks, audioIdx, audioSec, ready)

    @Test
    fun chunkAtBounds() {
        assertEquals(0, DubSync.chunkAt(all, 0.0)?.idx)
        assertEquals(0, DubSync.chunkAt(all, 119.99)?.idx)
        assertEquals(1, DubSync.chunkAt(all, 120.0)?.idx)
        assertNull(DubSync.chunkAt(all, 240.0))
        assertNull(DubSync.chunkAt(all, 300.0))
        assertEquals(3, DubSync.chunkAt(all, 400.0)?.idx)
        assertNull(DubSync.chunkAt(all, 480.0))
        assertNull(DubSync.chunkAt(emptyList(), 5.0))
    }

    @Test
    fun playlistFollowsContiguousChunksOnly() {
        assertEquals(listOf(0, 1), DubSync.playlistFrom(all, c0).map { it.idx })
        assertEquals(listOf(1), DubSync.playlistFrom(all, c1).map { it.idx })
        val c2 = chunk(2, 240.0, 360.0)
        assertEquals(listOf(0, 1, 2), DubSync.playlistFrom(all + c2, c0).map { it.idx })
        assertEquals(listOf(1, 2, 3), DubSync.playlistFrom((all + c2).sortedBy { it.start }, c1).map { it.idx })
    }

    @Test
    fun loadsChunkWithOffset() {
        val d = DubSync.decide(input(150.5))
        assertTrue(d is SyncDecision.Load)
        d as SyncDecision.Load
        assertEquals(listOf(1), d.chunks.map { it.idx })
        assertEquals(30.5, d.offsetSec, 1e-9)
        assertTrue(d.play)
    }

    @Test
    fun loadsPausedWhenVideoPaused() {
        val d = DubSync.decide(input(10.0, playing = false)) as SyncDecision.Load
        assertEquals(false, d.play)
    }

    @Test
    fun silentWithoutChunkOrAtOtherSpeed() {
        assertEquals(SyncDecision.Silent, DubSync.decide(input(300.0)))
        assertEquals(SyncDecision.Silent, DubSync.decide(input(10.0, speed = 1.5)))
        assertEquals(SyncDecision.Silent, DubSync.decide(input(10.0, speed = 0.5, audioIdx = 0, audioSec = 10.0)))
        assertEquals(SyncDecision.Silent, DubSync.decide(input(10.0, chunks = emptyList())))
        // 1.0 à l'arrondi près reste ×1
        assertTrue(DubSync.decide(input(10.0, speed = 1.001)) is SyncDecision.Load)
    }

    @Test
    fun steadyWithinTolerance() {
        assertEquals(SyncDecision.Steady(true), DubSync.decide(input(50.0, audioIdx = 0, audioSec = 50.1)))
        assertEquals(SyncDecision.Steady(true), DubSync.decide(input(50.0, audioIdx = 0, audioSec = 49.86)))
        assertEquals(SyncDecision.Steady(false), DubSync.decide(input(50.0, playing = false, audioIdx = 0, audioSec = 50.0)))
    }

    @Test
    fun driftBeyond150msSeeks() {
        val d = DubSync.decide(input(50.0, audioIdx = 0, audioSec = 49.8)) as SyncDecision.Seek
        assertEquals(50.0, d.offsetSec, 1e-9)
        val e = DubSync.decide(input(130.0, audioIdx = 1, audioSec = 130.4)) as SyncDecision.Seek
        assertEquals(10.0, e.offsetSec, 1e-9)
    }

    @Test
    fun noSeekWhileAudioBuffering() {
        assertEquals(SyncDecision.Steady(true), DubSync.decide(input(50.0, audioIdx = 0, audioSec = 20.0, ready = false)))
    }

    @Test
    fun jumpToOtherChunkReloads() {
        assertTrue(DubSync.decide(input(200.0, audioIdx = 0, audioSec = 100.0)) is SyncDecision.Load)
        // fin de playlist atteinte (audio fini : rien de chargé) alors que la vidéo est encore dans une tranche
        assertTrue(DubSync.decide(input(100.0, audioIdx = null, audioSec = null)) is SyncDecision.Load)
    }

    @Test
    fun mergeSpeechJoinsCloseIntervals() {
        val m = DubSync.mergeSpeech(
            listOf(chunk(0, 0.0, 120.0, 10.0 to 12.0, 12.3 to 14.0, 30.0 to 31.0), chunk(1, 120.0, 240.0, 5.0 to 6.0)),
        )
        assertEquals(listOf(5.0 to 6.0, 10.0 to 14.0, 30.0 to 31.0), m.map { it[0] to it[1] })
    }

    @Test
    fun duckGainRamps150ms() {
        val m = listOf(doubleArrayOf(10.0, 12.0))
        assertEquals(1f, DubSync.duckGainAt(9.0, m), 1e-6f)
        assertEquals(1f, DubSync.duckGainAt(9.85, m), 1e-6f)
        assertEquals(0.6f, DubSync.duckGainAt(9.925, m), 1e-4f)
        assertEquals(0.2f, DubSync.duckGainAt(10.0, m), 1e-6f)
        assertEquals(0.2f, DubSync.duckGainAt(11.0, m), 1e-6f)
        assertEquals(0.2f, DubSync.duckGainAt(12.0, m), 1e-6f)
        assertEquals(0.6f, DubSync.duckGainAt(12.075, m), 1e-4f)
        assertEquals(1f, DubSync.duckGainAt(12.15, m), 1e-6f)
        assertEquals(1f, DubSync.duckGainAt(50.0, m), 1e-6f)
        assertEquals(1f, DubSync.duckGainAt(5.0, emptyList()), 1e-6f)
    }

    @Test
    fun manifestUrlWithLifeSign() {
        assertEquals("https://s/api/matches/1/dub?t=12.3", DubSync.manifestUrl("https://s/api/matches/1/dub", 12.34, true))
        assertEquals("https://s/api/matches/1/dub", DubSync.manifestUrl("https://s/api/matches/1/dub", 12.34, false))
        assertEquals("https://s/d?x=1&t=0.0", DubSync.manifestUrl("https://s/d?x=1", -3.0, true))
    }

    @Test
    fun pollingStopsWhenReady() {
        val running = DubManifest("running", emptyList())
        assertEquals(15_000L, DubSync.nextPollDelayMs(running, false))
        assertEquals(15_000L, DubSync.nextPollDelayMs(null, false))
        assertEquals(1_000L, DubSync.nextPollDelayMs(running, true))
        assertNull(DubSync.nextPollDelayMs(DubManifest("ready", emptyList()), false))
    }

    @Test
    fun parseManifest() {
        val json = """{"status":"partial","chunks":[
          {"idx":1,"start":120,"end":240,"url":"/api/matches/7/dub/1.m4a","speech":[[121.0,123.5],[5,4],"x"]},
          {"idx":0,"start":0,"end":120.5,"url":"/api/matches/7/dub/0.m4a","speech":[[1,2]]},
          {"idx":2,"start":240,"end":300,"url":"http://evil/x.m4a"},
          {"idx":3,"start":300,"end":300,"url":"/a.m4a"},
          {"idx":4,"start":300,"end":360,"url":"https://evil.example/x.m4a"}
        ],"voices":{}}"""
        val m = DubManifest.parse(json, "https://land.example/api/matches/7/dub")
        assertNotNull(m)
        m!!
        assertEquals("partial", m.status)
        assertEquals(listOf(0, 1), m.chunks.map { it.idx })
        assertEquals("https://land.example/api/matches/7/dub/0.m4a", m.chunks[0].url)
        assertEquals(1, m.chunks[1].speech.size)
        assertEquals(121.0, m.chunks[1].speech[0][0], 0.0)
    }

    @Test
    fun parseGarbage() {
        assertNull(DubManifest.parse("<html>", "https://s/d"))
        val m = DubManifest.parse("""{"status":"none"}""", "https://s/d")!!
        assertTrue(m.chunks.isEmpty())
        assertEquals("none", m.status)
    }
}
