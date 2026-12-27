package app.basketland.update

import android.content.SharedPreferences
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.io.IOException
import java.security.MessageDigest

sealed interface UpdateState {
    data object Idle : UpdateState
    data object Checking : UpdateState
    data object UpToDate : UpdateState
    data class Available(val release: Release) : UpdateState
    data class Downloading(val release: Release, val percent: Int) : UpdateState
    /** APK téléchargé et contrôlé : reste à confirmer dans l'écran d'installation du système. */
    data class Ready(val release: Release, val file: File) : UpdateState
    /** Le système n'autorise pas encore l'appli à installer des applications. */
    data class NeedsPermission(val release: Release, val file: File) : UpdateState
    data class Failed(val message: String, val release: Release?) : UpdateState
}

/** Version à installer, dès qu'on la connaît. */
val UpdateState.release: Release?
    get() = when (this) {
        is UpdateState.Available -> release
        is UpdateState.Downloading -> release
        is UpdateState.Ready -> release
        is UpdateState.NeedsPermission -> release
        is UpdateState.Failed -> release
        else -> null
    }

/** Réseau : la liste des Releases, et le téléchargement (progression en octets reçus). */
interface ReleaseSource {
    fun releases(): String
    fun download(url: String, to: File, onBytes: (Long) -> Unit)
}

/** Installation par le système. */
interface ApkInstaller {
    fun allowed(): Boolean
    fun openPermission()
    fun install(apk: File)
}

/**
 * Mise à jour depuis les Releases GitHub (pas de Play Store sur la Fire TV) : cherche à chaque
 * ouverture de l'appli, propose, télécharge avec progression, contrôle l'empreinte, puis passe la
 * main à l'écran d'installation du système. Un seul par appli.
 */
class Updater(
    val current: String,
    private val api: String,
    private val source: ReleaseSource,
    private val installer: ApkInstaller,
    private val dir: File,
    private val prefs: SharedPreferences,
    private val scope: CoroutineScope,
    private val io: CoroutineDispatcher = Dispatchers.IO,
    private val now: () -> Long = System::currentTimeMillis,
) {
    private val _state = MutableStateFlow<UpdateState>(UpdateState.Idle)
    val state: StateFlow<UpdateState> = _state

    private val _prompt = MutableStateFlow(false)
    /** Vrai quand l'écran de mise à jour doit s'ouvrir de lui-même. */
    val prompt: StateFlow<Boolean> = _prompt

    private var checkedAt = 0L

    /** L'appli passe au premier plan : reprend une installation autorisée, sinon cherche sans rien montrer. */
    fun onForeground() {
        val s = _state.value
        if (s is UpdateState.NeedsPermission) {
            if (installer.allowed()) install(s.release, s.file)
            return
        }
        // GitHub accepte 60 requêtes par heure et par adresse : pas à chaque aller-retour.
        if (current.endsWith("-dev") || checkedAt != 0L && now() - checkedAt < RECHECK_MS) return
        check(quiet = true)
    }

    /** [quiet] : une panne de réseau ne se montre pas (recherche automatique). */
    fun check(quiet: Boolean = false) {
        val before = _state.value
        if (before is UpdateState.Checking || before is UpdateState.Downloading) return
        if (!quiet) _state.value = UpdateState.Checking
        scope.launch {
            val found = runCatching { withContext(io) { latestRelease(source.releases(), api) } }
            // Lancé en silence, un téléchargement a pu commencer entre-temps : ne pas l'écraser.
            if (quiet && _state.value != before) return@launch
            found.onFailure {
                if (it is CancellationException) throw it
                if (!quiet) _state.value = UpdateState.Failed("GitHub ne répond pas. Vérifiez la connexion, puis réessayez.", null)
            }.onSuccess { r ->
                checkedAt = now()
                if (r == null || compareVersions(r.version, current) <= 0) {
                    _state.value = UpdateState.UpToDate
                    withContext(io) { dir.listFiles()?.forEach { it.delete() } }
                    return@onSuccess
                }
                if (before !is UpdateState.Ready || before.release != r) _state.value = UpdateState.Available(r)
                if (quiet && !snoozed(r)) _prompt.value = true
            }
        }
    }

    /** L'écran s'est ouvert : ne plus le demander. */
    fun prompted() { _prompt.value = false }

    /** « Plus tard » : ne plus ouvrir l'écran pour cette version pendant un jour. Le menu la signale toujours. */
    fun later() {
        val r = _state.value.release ?: return
        prefs.edit().putString(KEY_VERSION, r.version).putLong(KEY_UNTIL, now() + DAY_MS).apply()
    }

    private fun snoozed(r: Release) = prefs.getString(KEY_VERSION, null) == r.version && now() < prefs.getLong(KEY_UNTIL, 0)

    /** Télécharge la version trouvée, puis l'installe. */
    fun update() {
        val s = _state.value
        if (s is UpdateState.Downloading) return
        val r = s.release ?: return
        _state.value = UpdateState.Downloading(r, 0)
        scope.launch {
            val apk = File(dir, "basketland-${r.version}.apk")
            runCatching { withContext(io) { fetch(r, apk) } }.onFailure {
                if (it is CancellationException) throw it
                _state.value = UpdateState.Failed("Le téléchargement a échoué. Réessayez.", r)
            }.onSuccess {
                if (installer.allowed()) install(r, apk) else _state.value = UpdateState.NeedsPermission(r, apk)
            }
        }
    }

    fun openPermission() {
        val r = _state.value.release
        runCatching { installer.openPermission() }.onFailure {
            _state.value = UpdateState.Failed("Réglage introuvable. Ouvrez les paramètres de la Fire TV.", r)
        }
    }

    /** Rouvre l'écran d'installation du système. */
    fun installAgain() {
        when (val s = _state.value) {
            is UpdateState.Ready -> install(s.release, s.file)
            is UpdateState.NeedsPermission -> install(s.release, s.file)
            else -> Unit
        }
    }

    private fun install(r: Release, apk: File) {
        _state.value = UpdateState.Ready(r, apk)
        runCatching { installer.install(apk) }.onFailure {
            _state.value = UpdateState.Failed("L'installation n'a pas pu s'ouvrir. Réessayez.", r)
        }
    }

    private fun fetch(r: Release, apk: File) {
        if (apk.exists() && intact(r, apk)) return
        dir.mkdirs()
        dir.listFiles()?.forEach { it.delete() }
        val part = File(dir, apk.name + ".part")
        source.download(r.apkUrl, part) { got ->
            val pct = if (r.size > 0) (got * 100 / r.size).toInt().coerceIn(0, 100) else 0
            if ((_state.value as? UpdateState.Downloading)?.percent != pct) _state.value = UpdateState.Downloading(r, pct)
        }
        if (!intact(r, part)) {
            part.delete()
            throw IOException("APK incomplet ou modifié")
        }
        if (!part.renameTo(apk)) throw IOException("APK non enregistré")
    }

    private fun intact(r: Release, f: File): Boolean {
        if (r.size > 0 && f.length() != r.size) return false
        val want = r.sha256 ?: return true
        val md = MessageDigest.getInstance("SHA-256")
        f.inputStream().use { i ->
            val buf = ByteArray(64 * 1024)
            while (true) {
                val n = i.read(buf)
                if (n < 0) break
                md.update(buf, 0, n)
            }
        }
        return md.digest().joinToString("") { "%02x".format(it) }.equals(want, ignoreCase = true)
    }

    companion object {
        private const val KEY_VERSION = "later_version"
        private const val KEY_UNTIL = "later_until"
        private const val DAY_MS = 24 * 3600 * 1000L
        private const val RECHECK_MS = 30 * 60 * 1000L
    }
}
