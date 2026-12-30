package app.basketland.player

import android.media.AudioDeviceInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class AudioOutputTest {
    @Test
    fun resumeDuSon() {
        assertNull(audioText(null, null, listOf(AudioDeviceInfo.TYPE_HDMI)))
        assertEquals(
            "c2.android.aac.decoder · 48 kHz · HDMI",
            audioText("c2.android.aac.decoder", 48_000, listOf(AudioDeviceInfo.TYPE_HDMI, AudioDeviceInfo.TYPE_HDMI_ARC)),
        )
        assertEquals("x · Bluetooth", audioText("x", null, listOf(AudioDeviceInfo.TYPE_BLUETOOTH_A2DP)))
    }
}
