package app.basketland

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TrustedUrlsTest {
    private val api = "https://git.vonrodbox.eu/api/v1/repos/Michael/basketland/releases?limit=30"

    @Test
    fun apkFromReleasesHostOnly() {
        assertTrue(TrustedUrls.isApk("https://git.vonrodbox.eu/Michael/basketland/releases/download/android-v0.2.0/basketland.apk", api))
        assertFalse(TrustedUrls.isApk("https://evil.example/basketland.apk", api))
        assertFalse(TrustedUrls.isApk("http://git.vonrodbox.eu/x.apk", api))
        assertFalse(TrustedUrls.isApk("https://git.vonrodbox.eu/x.zip", api))
        assertFalse(TrustedUrls.isApk("https://git.vonrodbox.eu.evil.com/x.apk", api))
        assertFalse(TrustedUrls.isApk("", api))
    }

    @Test
    fun githubReleasesDownloadFromGithubCom() {
        val gh = "https://api.github.com/repos/R0m1k3/basketland/releases?per_page=30"
        assertTrue(TrustedUrls.isApk("https://github.com/R0m1k3/basketland/releases/download/android-v0.4.0/basketland.apk", gh))
        assertFalse(TrustedUrls.isApk("https://api.github.com.evil.com/x.apk", gh))
        assertFalse(TrustedUrls.isApk("https://evil.example/basketland.apk", gh))
    }
}
