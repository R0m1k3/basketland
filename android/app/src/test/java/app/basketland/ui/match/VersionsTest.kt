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
