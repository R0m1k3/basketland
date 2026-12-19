package app.basketland.player

import app.basketland.data.AuthEvents
import app.basketland.data.InMemoryPrefs
import app.basketland.data.ResumeStore
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class PlayerSessionTest {
    private class FakePlayback : Playback {
        override var positionSec = 0L
        override var isPlaying = false
        var started: Pair<PlaybackPlan, Long>? = null
        var releases = 0
        private var listener: ((Boolean) -> Unit)? = null
        override fun start(plan: PlaybackPlan, startSec: Long) {
            started = plan to startSec
            positionSec = startSec
        }
        override fun seekTo(sec: Long) { positionSec = sec }
        override fun release() { releases++ }
        override fun onPlayingChanged(cb: (Boolean) -> Unit) { listener = cb }
        fun playing(p: Boolean) { isPlaying = p; listener?.invoke(p) }
    }

    private val plan = PlaybackPlan("u", "video/mp4", null, null)
    private val resume = ResumeStore(InMemoryPrefs())
    private val sent = mutableListOf<Pair<Long, Int>>()

    private fun TestScope.session(pb: FakePlayback) =
        PlayerSession(pb, { _, t -> sent += testScheduler.currentTime to t }, resume, 9, 7000, backgroundScope)

    @Test
    fun stopReleasesBothPlayers() = runTest {
        val pb = FakePlayback()
        val s = session(pb)
        s.start(plan, 0)
        s.stop()
        s.stop()
        assertEquals(1, pb.releases)
    }

    @Test
    fun watchingEvery20s() = runTest {
        val pb = FakePlayback()
        val s = session(pb)
        s.start(plan, 100)
        runCurrent()
        pb.playing(true)
        runCurrent()
        advanceTimeBy(20_001)
        assertEquals(listOf(0L to 100, 20_000L to 100), sent)
        s.stop()
    }

    @Test
    fun savesResumeOnStop() = runTest {
        val pb = FakePlayback()
        val s = session(pb)
        s.start(plan, 0)
        pb.positionSec = 600
        s.stop()
        assertEquals(600L, resume.get(9))
    }

    @Test
    fun seekByStaysPositive() = runTest {
        val pb = FakePlayback()
        val s = session(pb)
        s.start(plan, 5)
        s.seekBy(-10)
        assertEquals(0L, pb.positionSec)
        s.seekBy(10)
        assertEquals(10L, pb.positionSec)
        s.stop()
    }

    @Test
    fun unauthorizedStopsPlayback() = runTest {
        val pb = FakePlayback()
        val s = session(pb)
        s.start(plan, 0)
        runCurrent()
        AuthEvents.emit()
        runCurrent()
        assertEquals(1, pb.releases)
    }
}
