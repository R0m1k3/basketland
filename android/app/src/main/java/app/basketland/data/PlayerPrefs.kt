package app.basketland.data

import android.content.SharedPreferences
import app.basketland.player.SoundMode
import app.basketland.ui.Version

/** Taille des sous-titres (facteur de la taille d'origine), mêmes crans que le site. */
enum class SubSize(val label: String, val scale: Float) { S("S", 0.8f), M("M", 1f), L("L", 1.22f), XL("XL", 1.5f) }

/** Réglages du lecteur gardés d'un match à l'autre, sur la TV. */
class PlayerPrefs(private val prefs: SharedPreferences) {
    /** Dernière version choisie ; null : jamais choisie. */
    var version: Version?
        get() = prefs.getString("version", null)?.let { v -> Version.entries.firstOrNull { it.name == v } }
        set(v) = prefs.edit().putString("version", v?.name).apply()

    /** Hauteur d'image voulue ; null : Auto. */
    var quality: Int?
        get() = prefs.getInt("quality", 0).takeIf { it > 0 }
        set(v) = prefs.edit().putInt("quality", v ?: 0).apply()

    var subSize: SubSize
        get() = prefs.getString("subSize", null)?.let { v -> SubSize.entries.firstOrNull { it.name == v } } ?: SubSize.M
        set(v) = prefs.edit().putString("subSize", v.name).apply()

    var subTop: Boolean
        get() = prefs.getBoolean("subTop", false)
        set(v) = prefs.edit().putBoolean("subTop", v).apply()

    /** Retard des sous-titres, en dixièmes de seconde (0,5 s par défaut, comme le site). */
    var subDelay: Int
        get() = prefs.getInt("subDelay", DEFAULT_SUB_DELAY)
        set(v) = prefs.edit().putInt("subDelay", v.coerceIn(-100, 100)).apply()

    /** Niveau du son d'origine sous la voix française. */
    var room: Float
        get() = prefs.getFloat("room", DEFAULT_ROOM)
        set(v) = prefs.edit().putFloat("room", v).apply()

    /** Présentation du son à la TV. */
    var sound: SoundMode
        get() = prefs.getString("sound", null)?.let { v -> SoundMode.entries.firstOrNull { it.name == v } } ?: SoundMode.HD_VOICE
        set(v) = prefs.edit().putString("sound", v.name).apply()

    companion object {
        const val DEFAULT_SUB_DELAY = 5
        const val DEFAULT_ROOM = 0.3f
        val ROOMS = listOf(0.15f, DEFAULT_ROOM, 0.5f)
    }
}
