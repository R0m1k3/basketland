package app.basketland

import android.content.Context
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.Modifier
import androidx.tv.material3.MaterialTheme
import app.basketland.data.Api
import app.basketland.data.PersistentCookieJar
import app.basketland.data.PlayerPrefs
import app.basketland.data.ResumeStore
import app.basketland.data.buildClient
import app.basketland.ui.AppGraph
import app.basketland.ui.AppNav
import app.basketland.ui.appScreens
import app.basketland.ui.theme.BasketlandTheme
import app.basketland.update.GitHubReleases
import app.basketland.update.SystemInstaller
import app.basketland.update.Updater
import kotlinx.coroutines.MainScope
import okhttp3.HttpUrl.Companion.toHttpUrl
import java.io.File

/** Appli Fire TV : une seule activité, tous les écrans en Compose (plus de WebView). */
class MainActivity : ComponentActivity() {

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val graph = graph(this)
        setContent {
            BasketlandTheme {
                Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) { AppNav(graph) }
            }
        }
    }

    override fun onStart() {
        super.onStart()
        graph(this).updater.onForeground()
    }

    companion object {
        private var cached: AppGraph? = null

        /** Client et API partagés par toute l'appli (un seul cookie jar). */
        fun graph(ctx: Context): AppGraph = cached ?: run {
            val base = (BuildConfig.SITE_URL.trimEnd('/') + "/").toHttpUrl()
            val jar = PersistentCookieJar(ctx.applicationContext.getSharedPreferences("session", Context.MODE_PRIVATE))
            val api = Api(buildClient(base, jar, "BasketLand-FireTV/${BuildConfig.VERSION_NAME}"), base)
            val resume = ResumeStore(ctx.applicationContext.getSharedPreferences("resume", Context.MODE_PRIVATE))
            val player = PlayerPrefs(ctx.applicationContext.getSharedPreferences("player", Context.MODE_PRIVATE))
            AppGraph(api, jar, appScreens(api, resume, player), updater(ctx.applicationContext)).also { cached = it }
        }

        private fun updater(app: Context) = Updater(
            current = BuildConfig.VERSION_NAME,
            api = BuildConfig.RELEASES_API,
            source = GitHubReleases(BuildConfig.RELEASES_API),
            installer = SystemInstaller(app),
            dir = File(app.cacheDir, "updates"),
            prefs = app.getSharedPreferences("update", Context.MODE_PRIVATE),
            // Vit autant que l'appli : quitter l'écran n'arrête pas le téléchargement.
            scope = MainScope(),
        )
    }
}
