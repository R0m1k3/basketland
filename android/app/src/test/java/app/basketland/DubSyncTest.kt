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
    fun prefetchAcrossOverlappingFilesWithoutRepeatingSilence() {
        val m = mutableListOf(
            chunk(1, 120.0, 240.0, 237.0 to 239.83),
            chunk(2, 239.88, 360.0, 239.88 to 242.0, 355.0 to 358.68),
            chunk(3, 359.56, 480.0, 359.56 to 361.0),
        )
        DubSync.alignSilence(m)
        assertEquals(239.88, m[0].end, 1e-6)
        assertEquals(240.0, m[0].fileEnd, 1e-6)
        assertEquals(359.56, m[1].end, 1e-6)
        assertEquals(360.0, m[1].fileEnd, 1e-6)
        assertEquals(m, DubSync.playlistFrom(m, m.first()))
        assertEquals(2, DubSync.chunkAt(m, 239.88)?.idx)
        assertEquals(3, DubSync.chunkAt(m, 359.56)?.idx)
        val transition = SyncInput(239.89, true, 1.0, m, 1, 239.85, true, m)
        assertEquals(SyncDecision.Steady(true), DubSync.decide(transition))
        assertTrue(DubSync.decide(transition.copy(playlist = listOf(m.first()))) is SyncDecision.Load)
        assertTrue(DubSync.decide(transition.copy(audioSec = 239.50)) is SyncDecision.Load)
        assertTrue(DubSync.decide(transition.copy(videoPlaying = false)) is SyncDecision.Load)
    }

    @Test
    fun preserveLastWordAndSkipOnlyTheNextLeadingSilence() {
        val m = mutableListOf(
            chunk(0, 0.0, 120.4, 118.0 to 120.4),
            chunk(1, 120.0, 240.0, 120.45 to 121.6),
        )
        DubSync.alignSilence(m)
        assertEquals(120.4, m[0].end, 1e-6)
        assertEquals(120.4, m[1].start, 1e-6)
        assertEquals(120.0, m[1].fileStart, 1e-6)
        assertEquals(0, DubSync.chunkAt(m, 120.39)?.idx)
        assertEquals(1, DubSync.chunkAt(m, 120.41)?.idx)
        assertEquals(120.45, DubSync.audibleAt(120.45, true, m[1], 0.05, true)!!, 1e-6)
    }

    @Test
    fun alignOnlyWhenThereIsSpaceBetweenWords() {
        val a = chunk(0, 0.0, 120.5, 116.0 to 120.2)
        val b = chunk(1, 120.0, 240.0, 120.3 to 121.0)
        val m = mutableListOf(a, b)
        DubSync.alignSilence(m)
        assertEquals(120.25, m[0].end, 1e-6)
        assertEquals(120.25, m[1].start, 1e-6)
        for (next in listOf(chunk(1, 120.0, 240.0), chunk(1, 120.0, 240.0, 120.1 to 121.0))) {
            val overlap = mutableListOf(a, next)
            DubSync.alignSilence(overlap)
            assertEquals(listOf(a, next), overlap)
        }
    }

    @Test
    fun correctedCurrentChunkIsReloadedEvenWithTheSameIndex() {
        val loaded = listOf(c0, c1)
        val current = c0.copy(url = c0.url + "?v=2")
        assertEquals(emptyList<DubChunk>(), DubSync.revisedPlaylist(loaded, 0, listOf(current, c1)))
        assertEquals(emptyList<DubChunk>(), DubSync.revisedPlaylist(loaded, 0, listOf(c1)))
        assertEquals(emptyList<DubChunk>(), DubSync.revisedPlaylist(loaded, 0, listOf(c0.copy(start = 0.1), c1)))
        assertNull(DubSync.revisedPlaylist(loaded, 1, listOf(current, c1)))
    }

    @Test
    fun changedFutureChunkOnlyReplacesTheQueueAfterThePlayingItem() {
        val loaded = listOf(c0, c1)
        val next = c1.copy(url = c1.url + "?v=2")
        assertEquals(listOf(c0, next), DubSync.revisedPlaylist(loaded, 0, listOf(c0, next, c3)))
        assertEquals(listOf(c0), DubSync.revisedPlaylist(loaded, 0, listOf(c0, c3)))
        assertEquals(loaded, DubSync.revisedPlaylist(listOf(c0), 0, all))
        // De nouveaux tableaux d'intervalles ne signifient pas que le son a changé.
        val moreSpeech = c0.copy(speech = listOf(doubleArrayOf(5.0, 7.0)))
        assertNull(DubSync.revisedPlaylist(loaded, 0, listOf(moreSpeech, c1)))
        assertNull(DubSync.revisedPlaylist(emptyList(), 0, all))
    }

    @Test
    fun onlyAttenuateOriginalWhenTheFrenchTrackIsPlayingInSync() {
        assertEquals(122.12, DubSync.audibleAt(122.0, true, c1, 2.12, true)!!, 1e-6)
        assertNull(DubSync.audibleAt(122.0, true, c1, 2.0, false)) // mise en mémoire tampon
        assertNull(DubSync.audibleAt(122.0, false, c1, 2.0, true)) // pause ou perte du focus
        assertNull(DubSync.audibleAt(122.0, true, null, 2.0, true))
        assertNull(DubSync.audibleAt(122.0, true, c1, 1.7, true)) // recalage
        assertNull(DubSync.audibleAt(240.0, true, c1, 120.0, true))
    }

    @Test
    fun failedAudioDoesNotLoopOrBlockCorrectedAudio() {
        val retry = DubRetry()
        assertEquals(false, retry.blocked(c0.url, 1000))
        retry.failed(c0.url, 1000)
        assertTrue(retry.blocked(c0.url, 5999))
        assertEquals(false, retry.blocked(c1.url, 1250))
        assertEquals(false, retry.blocked(c0.url + "?v=2", 1250))
        assertEquals(false, retry.blocked(c0.url, 6000))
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
    fun duckGainKeepsTheRoomLowThroughPauses() {
        val m = listOf(doubleArrayOf(10.0, 12.0))
        assertEquals(1f, DubSync.duckGainAt(9.75, m), 1e-6f)
        assertEquals(0.55f, DubSync.duckGainAt(9.875, m), 1e-5f)
        for (i in 0..100) {
            assertEquals(0.1f, DubSync.duckGainAt(10.0 + i / 20.0, m), 1e-6f)
        }
        assertEquals(0.19f, DubSync.duckGainAt(17.0, m), 1e-6f)
        assertEquals(0.595f, DubSync.duckGainAt(18.5, m), 1e-6f)
        assertEquals(1f, DubSync.duckGainAt(20.0, m), 1e-6f)
        assertEquals(1f, DubSync.duckGainAt(50.0, m), 1e-6f)
        assertEquals(1f, DubSync.duckGainAt(5.0, emptyList()), 1e-6f)
    }

    @Test
    fun nextLineInterruptsRecoveryWithoutJump() {
        val m = DubSync.mergeSpeech(listOf(
            chunk(0, 0.0, 14.0, 10.0 to 12.0),
            chunk(1, 14.0, 30.0, 16.25 to 18.0, 21.0 to 22.0),
        ))
        assertEquals(0.145f, DubSync.duckGainAt(16.0, m), 1e-6f)
        assertEquals(0.1225f, DubSync.duckGainAt(16.125, m), 1e-6f)
        for (i in 0..115) {
            assertEquals(0.1f, DubSync.duckGainAt(16.25 + i / 20.0, m), 1e-6f)
        }
        assertEquals(1f, DubSync.duckGainAt(30.0, m), 1e-6f)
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
        assertEquals(1_000L, DubSync.nextPollDelayMs(DubManifest("ready", all), true))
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
