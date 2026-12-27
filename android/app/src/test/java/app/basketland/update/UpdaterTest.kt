package app.basketland.update

import app.basketland.data.InMemoryPrefs
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.io.IOException
import java.security.MessageDigest

private const val API = "https://api.github.com/repos/R0m1k3/basketland/releases?per_page=30"
private val APK = ByteArray(1000) { it.toByte() }
private val SHA = MessageDigest.getInstance("SHA-256").digest(APK).joinToString("") { "%02x".format(it) }

private fun rel(v: String, sha: String? = SHA, host: String = "github.com", extra: String = "") =
    """{"tag_name":"android-v$v"$extra,"assets":[{"name":"basketland.apk","size":1000,"digest":${sha?.let { "\"sha256:$it\"" }},
       "browser_download_url":"https://$host/R0m1k3/basketland/releases/download/android-v$v/basketland.apk"}]}"""

class UpdaterTest {
    @get:Rule val tmp = TemporaryFolder()

    private var json = "[${rel("0.5.0")}]"
    private var body = APK
    private var down = false
    private var downloads = 0
    private var allowed = true
    private val installed = mutableListOf<File>()
    private var time = 1_000_000_000L
    private val prefs = InMemoryPrefs()

    private fun updater(current: String = "0.4.0") = Updater(
        current, API,
        object : ReleaseSource {
            override fun releases() = if (down) throw IOException("coupé") else json
            override fun download(url: String, to: File, onBytes: (Long) -> Unit) { downloads++; to.writeBytes(body); onBytes(body.size.toLong()) }
        },
        object : ApkInstaller {
            override fun allowed() = allowed
            override fun openPermission() = Unit
            override fun install(apk: File) { installed += apk }
        },
        File(tmp.root, "updates"), prefs, CoroutineScope(Dispatchers.Unconfined), Dispatchers.Unconfined, { time },
    )

    @Test
    fun comparaisonNumerique() {
        assertTrue(compareVersions("1.2.10", "1.2.9") > 0)
        assertTrue(compareVersions("1.0", "1.0.1") < 0)
        assertEquals(0, compareVersions("0.1.0-dev", "0.1.0"))
    }

    @Test
    fun plusRecenteReleaseAndroid() {
        val list = "[${rel("0.9.0")},${rel("0.10.0")},${rel("0.11.0", extra = ",\"draft\":true")},${rel("0.12.0", host = "ailleurs.test")},{\"tag_name\":\"v3\"}]"
        assertEquals("0.10.0", latestRelease(list, API)?.version)
        assertNull(latestRelease("[]", API))
    }

    @Test
    fun ouvertureProposePuisInstalle() {
        val u = updater()
        u.onForeground()
        assertTrue(u.prompt.value)
        u.update()
        assertArrayFile(installed.single())
        assertTrue(u.state.value is UpdateState.Ready)
        // Installation refusée puis relancée : pas de second téléchargement.
        u.update()
        assertEquals(1, downloads)
        assertEquals(2, installed.size)
    }

    private fun assertArrayFile(f: File) = assertTrue(f.readBytes().contentEquals(APK))

    @Test
    fun plusTardNeRouvrePasMaisResteSignale() {
        updater().apply { onForeground(); prompted(); later() }
        val again = updater()
        again.onForeground()
        assertFalse(again.prompt.value)
        assertEquals("0.5.0", again.state.value.release?.version)
        time += 25 * 3600 * 1000L
        assertTrue(updater().apply { onForeground() }.prompt.value)
    }

    @Test
    fun apkModifieJamaisInstalle() {
        body = ByteArray(1000)
        val u = updater()
        u.check(); u.update()
        assertTrue(u.state.value is UpdateState.Failed)
        assertTrue(installed.isEmpty())
        assertTrue(File(tmp.root, "updates").listFiles()!!.isEmpty())
        // « Réessayer » repart de la version trouvée.
        body = APK
        u.update()
        assertEquals(1, installed.size)
    }

    @Test
    fun autorisationAccordeeAuRetourDesReglages() {
        allowed = false
        val u = updater()
        u.check(); u.update()
        assertTrue(u.state.value is UpdateState.NeedsPermission)
        u.onForeground()
        assertTrue(installed.isEmpty())
        allowed = true
        u.onForeground()
        assertEquals(1, installed.size)
    }

    @Test
    fun panneDiscreteEnAutomatiqueDiteALaDemande() {
        down = true
        val u = updater()
        u.onForeground()
        assertEquals(UpdateState.Idle, u.state.value)
        u.check()
        assertTrue(u.state.value is UpdateState.Failed)
        down = false
        json = "[${rel("0.4.0")}]"
        u.check()
        assertEquals(UpdateState.UpToDate, u.state.value)
    }
}
