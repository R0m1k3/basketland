package app.basketland.ui.login

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.tv.material3.Button
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text

@Composable
fun LoginScreen(vm: LoginViewModel, onLoggedIn: () -> Unit) {
    val state by vm.state.collectAsState()
    val focus = remember { FocusRequester() }
    DisposableEffect(vm) {
        vm.start()
        onDispose { vm.cancel() }
    }
    LaunchedEffect(state) {
        if (state == LoginState.Done) onLoggedIn()
        runCatching { focus.requestFocus() }
    }
    Column(
        Modifier.fillMaxSize(),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Text("BasketLand", style = MaterialTheme.typography.displaySmall, color = MaterialTheme.colorScheme.primary)
        Spacer(Modifier.height(32.dp))
        when (val s = state) {
            LoginState.Starting, LoginState.Done -> Text("Connexion…", style = MaterialTheme.typography.titleLarge)
            is LoginState.Code -> {
                Text("Sur votre téléphone ou votre ordinateur, ouvrez", style = MaterialTheme.typography.titleMedium)
                Text(s.url, style = MaterialTheme.typography.headlineSmall, color = MaterialTheme.colorScheme.primary)
                Spacer(Modifier.height(16.dp))
                Text("et saisissez le code", style = MaterialTheme.typography.titleMedium)
                Text(s.userCode, fontSize = 72.sp, fontWeight = FontWeight.Bold, letterSpacing = 6.sp)
            }
            is LoginState.Error -> Text(s.message, style = MaterialTheme.typography.titleLarge)
        }
        Spacer(Modifier.height(32.dp))
        Button(onClick = { vm.retry() }, modifier = Modifier.focusRequester(focus)) { Text("Nouveau code") }
    }
}
