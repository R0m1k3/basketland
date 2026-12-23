/** Le WAV reste écoutable lorsqu'un proxy a supprimé l'en-tête facultatif. */
export interface PreviewTiming {
  duration: number;
  slot: number;
  tempo: number;
  overrun: boolean;
  track: boolean;
}

export function readTiming(raw: string | null): PreviewTiming | null {
  if (!raw) return null;
  try {
    const t = JSON.parse(raw);
    if (t && Number.isFinite(t.duration) && t.duration > 0
      && Number.isFinite(t.slot) && t.slot > 0
      && Number.isFinite(t.tempo) && t.tempo >= 1 && t.tempo <= 1.3
      && typeof t.overrun === 'boolean' && typeof t.track === 'boolean') return t;
  } catch { /* L'enregistrement suffit pour vérifier la diction. */ }
  return null;
}

export function decimal(value: number): string {
  return value.toLocaleString('fr-FR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
}

export function timingMessage(t: PreviewTiming): string {
  const duration = `${decimal(t.duration)} s de voix pour ${decimal(t.slot)} s disponibles.`;
  if (t.overrun) return `${duration} Le commentaire risque de déborder, même accéléré. Essayez une phrase plus courte.`;
  if (t.tempo > 1) return `${duration} Le montage pourrait accélérer cette phrase à ×${decimal(t.tempo)}.`;
  return `${duration} Cette prise tient dans le temps prévu à vitesse normale.`;
}
