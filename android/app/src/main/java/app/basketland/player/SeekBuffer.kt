package app.basketland.player

/**
 * Appuis successifs sur gauche / droite réunis en UN saut, envoyé quand la télécommande se tait.
 * Un saut par appui rechargeait la vidéo à chaque fois, et repartait d'une position périmée.
 */
class SeekBuffer {
    private var target: Long? = null
    private var lastMs = 0L

    /** Cible affichée pendant les appuis ; null : aucun saut en attente. */
    val pending: Long? get() = target

    fun add(deltaSec: Int, positionSec: Long, durationSec: Long?, nowMs: Long): Long {
        val max = durationSec?.let { (it - END_MARGIN).coerceAtLeast(0) } ?: Long.MAX_VALUE
        val t = ((target ?: positionSec) + deltaSec).coerceIn(0, max)
        target = t
        lastMs = nowMs
        return t
    }

    /** Rend la cible une seule fois, [SETTLE_MS] après le dernier appui. */
    fun due(nowMs: Long): Long? = target?.takeIf { nowMs - lastMs >= SETTLE_MS }?.also { target = null }

    companion object {
        const val SETTLE_MS = 450L
        private const val END_MARGIN = 5L

        /** Pas du saut selon le nombre de répétitions de la touche (appui long). */
        fun step(repeat: Int): Int = when {
            repeat < 6 -> 10
            repeat < 16 -> 30
            else -> 60
        }
    }
}
