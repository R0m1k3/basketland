package app.basketland.player

import app.basketland.data.MatchDto
import app.basketland.data.Video
import app.basketland.ui.Version
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PlaybackPlanTest {
    private val abs: (String) -> String = { "https://h$it" }
    private val hls = MatchDto(5, video = Video(true, "X", 7000.0, "hls", "/api/video/X/master.m3u8"))
    private val mp4 = MatchDto(5, video = Video(true, "X", 7000.0, "mp4", "/api/video/X/file.mp4"))

    @Test
    fun hlsVo() {
        val p = planFor(hls, Version.VO, null, null, abs)
        assertEquals(PlaybackPlan("https://h/api/video/X/master.m3u8", "application/x-mpegURL", null, null), p)
    }

    @Test
    fun mp4WithQuality() {
        assertEquals("https://h/api/video/X/file.mp4?q=sd", planFor(mp4, Version.VO, "sd", "hd", abs).url)
        assertEquals("https://h/api/video/X/file.mp4", planFor(mp4, Version.VO, "hd", "hd", abs).url)
        assertEquals("https://h/api/video/X/file.mp4", planFor(mp4, Version.VO, null, "hd", abs).url)
        assertEquals("video/mp4", planFor(mp4, Version.VO, null, null, abs).mime)
        // Pas de paramètre de qualité en HLS.
        assertEquals("https://h/api/video/X/master.m3u8", planFor(hls, Version.VO, "sd", "hd", abs).url)
    }

    @Test
    fun vfSubs() {
        val p = planFor(hls, Version.VF_SUBS, null, null, abs)
        assertEquals("https://h/api/matches/5/subtitles.vtt", p.subtitlesUrl)
        assertNull(p.dubManifestUrl)
    }

    @Test
    fun vfDub() {
        val p = planFor(hls, Version.VF_DUB, null, null, abs)
        assertEquals("https://h/api/matches/5/dub", p.dubManifestUrl)
        assertNull(p.subtitlesUrl)
    }
}
