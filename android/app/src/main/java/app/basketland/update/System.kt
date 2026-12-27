package app.basketland.update

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.core.content.FileProvider
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.File
import java.io.IOException

/** GitHub, par un client à part : aucun cookie de l'appli n'y part. */
class GitHubReleases(private val api: String, private val http: OkHttpClient = OkHttpClient()) : ReleaseSource {
    override fun releases(): String {
        val req = Request.Builder().url(api).header("Accept", "application/vnd.github+json").build()
        return http.newCall(req).execute().use { r ->
            if (!r.isSuccessful) throw IOException("GitHub ${r.code}")
            r.body!!.string()
        }
    }

    override fun download(url: String, to: File, onBytes: (Long) -> Unit) {
        http.newCall(Request.Builder().url(url).build()).execute().use { r ->
            if (!r.isSuccessful) throw IOException("GitHub ${r.code}")
            var got = 0L
            r.body!!.byteStream().use { input ->
                to.outputStream().use { out ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        val n = input.read(buf)
                        if (n < 0) break
                        out.write(buf, 0, n)
                        got += n
                        onBytes(got)
                    }
                }
            }
        }
    }
}

/** Écran d'installation du système. L'APK lui est prêté par le `FileProvider` de l'appli. */
class SystemInstaller(private val ctx: Context) : ApkInstaller {
    override fun allowed(): Boolean = ctx.packageManager.canRequestPackageInstalls()

    override fun openPermission() {
        val one = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${ctx.packageName}"))
        // Selon la version de Fire OS, le réglage de l'appli n'a pas d'écran direct : réglages généraux.
        runCatching { ctx.startActivity(one.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            .recoverCatching { ctx.startActivity(Intent(Settings.ACTION_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            .getOrThrow()
    }

    override fun install(apk: File) {
        val uri = FileProvider.getUriForFile(ctx, ctx.packageName + ".updates", apk)
        ctx.startActivity(
            Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, "application/vnd.android.package-archive")
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK),
        )
    }
}
