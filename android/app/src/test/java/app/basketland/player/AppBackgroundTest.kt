package app.basketland.player

import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import org.junit.Assert.assertEquals
import org.junit.Test

class AppBackgroundTest {
    private class Owner : LifecycleOwner {
        val registry = LifecycleRegistry.createUnsafe(this)
        override val lifecycle: Lifecycle get() = registry
    }

    @Test
    fun firesOnceWhenAppStopsOnly() {
        val app = Owner().apply { registry.currentState = Lifecycle.State.RESUMED }
        val entry = Owner().apply { registry.currentState = Lifecycle.State.RESUMED }
        var calls = 0
        val remove = onAppBackground(app.lifecycle) { calls++ }
        // Navigation qui quitte l'écran : seul le cycle de l'entrée passe à CREATED.
        entry.registry.currentState = Lifecycle.State.CREATED
        assertEquals(0, calls)
        app.registry.currentState = Lifecycle.State.CREATED
        assertEquals(1, calls)
        remove()
        app.registry.currentState = Lifecycle.State.RESUMED
        app.registry.currentState = Lifecycle.State.CREATED
        assertEquals(1, calls)
    }
}
