package app.basketland.player

import androidx.media3.common.AudioAttributes
import androidx.media3.common.C

/**
 * Comment le son est présenté à la Fire TV, au choix dans le lecteur : la voix y sonne compressée
 * alors qu'elle est parfaite sur PC, avec les mêmes fichiers.
 */
enum class SoundMode(val label: String) {
    /** Match annoncé « film », voix française annoncée « parole » : l'appareil peut leur appliquer un traitement. */
    CURRENT("Actuel"),

    /** Aucun type annoncé, comme avant la 0.4.0. */
    NEUTRAL("Neutre"),

    /** Neutre, et la voix française (24 kHz mono) convertie par l'appli ([VoiceUpsampler]), comme le fait un navigateur. */
    HD_VOICE("Voix HD");

    /** Son du match. */
    val match: AudioAttributes get() = media(C.AUDIO_CONTENT_TYPE_MOVIE)

    /** Voix française. */
    val voice: AudioAttributes get() = media(C.AUDIO_CONTENT_TYPE_SPEECH)

    private fun media(type: Int): AudioAttributes =
        AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(if (this == CURRENT) type else C.AUDIO_CONTENT_TYPE_UNKNOWN).build()
}
