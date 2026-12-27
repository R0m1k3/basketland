package app.basketland.ui.common

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.unit.dp
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import app.basketland.data.ApiResult

/** Message centré (chargement, liste vide…). */
@Composable
fun CenterMessage(text: String) {
    Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
        Text(text, style = MaterialTheme.typography.titleLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/**
 * Affiche le chargement, l'erreur (avec « Réessayer » qui prend le focus) ou le contenu.
 * Le 401 est traité par la navigation (retour à la connexion) : ici, simple message.
 */
@Composable
fun <T> LoadState(result: ApiResult<T>?, onRetry: () -> Unit, content: @Composable (T) -> Unit) {
    when (result) {
        null -> Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
            Spinner()
        }
        is ApiResult.Ok -> content(result.value)
        ApiResult.Unauthorized -> CenterMessage("Session expirée")
        is ApiResult.Failed -> {
            val focus = remember { FocusRequester() }
            Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
                Text(result.message, style = MaterialTheme.typography.titleLarge)
                Spacer(Modifier.height(24.dp))
                PillButton("Réessayer", onClick = onRetry, modifier = Modifier.focusRequester(focus))
            }
            LaunchedEffect(result) { runCatching { focus.requestFocus() } }
        }
    }
}
