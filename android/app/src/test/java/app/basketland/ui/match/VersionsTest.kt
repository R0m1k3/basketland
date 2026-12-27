package app.basketland.ui.match

import app.basketland.ui.Version
import org.junit.Assert.assertEquals
import org.junit.Test

class VersionsTest {
    @Test
    fun versionsTable() {
        assertEquals(emptyList<VersionOption>(), versions(false, "ready", "ready", null))
        assertEquals(listOf(VersionOption(Version.VO, true, "VO")), versions(true, "none", "none", null))
        assertEquals(
            listOf(
                VersionOption(Version.VO, true, "VO"),
                VersionOption(Version.VF_SUBS, true, "VF sous-titrée"),
                VersionOption(Version.VF_DUB, true, "VF doublée"),
            ),
            versions(true, "ready", "ready", null),
        )
        assertEquals(
            listOf(
                VersionOption(Version.VO, true, "VO"),
                VersionOption(Version.VF_SUBS, false, "VF en préparation"),
                VersionOption(Version.VF_DUB, false, "Doublage en cours (50 %)"),
            ),
            versions(true, "running", "partial", 50),
        )
        assertEquals(VersionOption(Version.VF_SUBS, false, "VF en préparation"), versions(true, "queued", "disabled", null)[1])
        assertEquals(1, versions(true, "failed", "failed", null).size)
        assertEquals(VersionOption(Version.VF_DUB, false, "Doublage en cours"), versions(true, "none", "waiting", null)[1])
    }
}

class DefaultVersionTest {
    private fun opts(vararg ready: Version) = Version.entries.map { VersionOption(it, it in ready, it.name) }

    @Test
    fun doubleeDOfficePuisSousTitreePuisVo() {
        assertEquals(Version.VF_DUB, defaultVersion(opts(Version.VO, Version.VF_SUBS, Version.VF_DUB), null))
        assertEquals(Version.VF_SUBS, defaultVersion(opts(Version.VO, Version.VF_SUBS), null))
        assertEquals(Version.VO, defaultVersion(opts(Version.VO), null))
        assertEquals(null, defaultVersion(opts(), null))
    }

    @Test
    fun dernierChoixGardeSIlEstPret() {
        assertEquals(Version.VO, defaultVersion(opts(Version.VO, Version.VF_DUB), Version.VO))
        assertEquals(Version.VF_SUBS, defaultVersion(opts(Version.VO, Version.VF_SUBS), Version.VF_DUB))
    }
}
