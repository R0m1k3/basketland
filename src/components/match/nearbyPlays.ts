import type { PlayPosition } from '@/components/MatchClient';
import type { PlayItem } from './PlayByPlay';

/**
 * Le commentaire peut revenir sur le tir précédent. On n’extrapole pas
 * l’heure d’une action sans repère vidéo et on ignore la suite du match.
 */
export function nearbyPlays(
  positions: readonly PlayPosition[], plays: readonly PlayItem[], start: number, end: number,
) {
  if (!Number.isFinite(start) || !Number.isFinite(end) || start < 0 || end < start) return [];
  const bySeq = new Map<number, number>();
  for (const [seq, time] of positions) {
    if (Number.isFinite(time) && time >= 0 && time >= start - 12 && time <= end) bySeq.set(seq, time);
  }
  const found: { play: PlayItem; time: number }[] = [];
  for (const play of plays) {
    if (play.type !== 'play' || !play.text.trim()) continue;
    const time = bySeq.get(play.seq);
    if (time === undefined) continue;
    found.push({ play, time });
    bySeq.delete(play.seq);
  }
  // Sélection par proximité, puis présentation dans l’ordre du match.
  return found.sort((a, b) => Math.abs(a.time - start) - Math.abs(b.time - start) || b.play.seq - a.play.seq)
    .slice(0, 3).sort((a, b) => a.time - b.time || a.play.seq - b.play.seq);
}
