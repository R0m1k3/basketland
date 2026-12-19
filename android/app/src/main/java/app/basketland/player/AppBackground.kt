package app.basketland.player

import android.content.Context
import android.content.ContextWrapper
import androidx.activity.ComponentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver

/**
 * Appelle [action] quand l'appli passe en arrière-plan (ON_STOP du cycle de vie de l'activité).
 * Ne pas brancher sur le cycle d'une entrée de navigation : il passe aussi à CREATED quand on
 * quitte l'écran, ce qui déclencherait un second retour arrière. Renvoie de quoi se désabonner.
 */
fun onAppBackground(appLifecycle: Lifecycle, action: () -> Unit): () -> Unit {
    val obs = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_STOP) action() }
    appLifecycle.addObserver(obs)
    return { appLifecycle.removeObserver(obs) }
}

/** Activité qui porte ce contexte (Compose peut l'envelopper). */
tailrec fun Context.componentActivity(): ComponentActivity? = when (this) {
    is ComponentActivity -> this
    is ContextWrapper -> baseContext.componentActivity()
    else -> null
}
