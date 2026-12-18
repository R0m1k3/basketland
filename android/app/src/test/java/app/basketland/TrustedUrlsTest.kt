package app.basketland

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TrustedUrlsTest {
    private val site = "https://land.vonrodbox.eu"
    private val api = "https://git.vonrodbox.eu/api/v1/repos/Michael/basketland/releases?limit=30"

    @Test
    fun siteOnly() {
        assertTrue(TrustedUrls.isSite("https://land.vonrodbox.eu/matchs/1", site))
        assertTrue(TrustedUrls.isSite("https://LAND.vonrodbox.eu", site))
        assertFalse(TrustedUrls.isSite("http://land.vonrodbox.eu/", site))
        assertFalse(TrustedUrls.isSite("https://land.vonrodbox.eu.evil.com/", site))
        assertFalse(TrustedUrls.isSite("https://land.vonrodbox.eu:8443/", site))
        assertFalse(TrustedUrls.isSite("https://user@land.vonrodbox.eu/", site))
        assertFalse(TrustedUrls.isSite("about:blank", site))
        assertFalse(TrustedUrls.isSite(null, site))
    }

    @Test
    fun apkFromReleasesHostOnly() {
        assertTrue(TrustedUrls.isApk("https://git.vonrodbox.eu/Michael/basketland/releases/download/android-v0.2.0/basketland.apk", api))
        assertFalse(TrustedUrls.isApk("https://evil.example/basketland.apk", api))
        assertFalse(TrustedUrls.isApk("http://git.vonrodbox.eu/x.apk", api))
        assertFalse(TrustedUrls.isApk("https://git.vonrodbox.eu/x.zip", api))
        assertFalse(TrustedUrls.isApk("https://git.vonrodbox.eu.evil.com/x.apk", api))
        assertFalse(TrustedUrls.isApk("", api))
    }
}
