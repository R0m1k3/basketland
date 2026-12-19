/**
 * État de la VF doublée tel que le montre le bandeau sous le lecteur, tiré du
 * manifeste GET /api/matches/[id]/dub (lu sans `?t=` : aucun effet de bord).
 */
export interface DubBannerState {
  status: 'none' | 'waiting' | 'running' | 'partial' | 'ready' | 'disabled' | 'failed';
  reason?: string;
  /** Pendant le travail : tronçons doublés sur tronçons traduits publiés. */
  progress?: { done: number; total: number };
  /** Étape en cours (ou téléchargement des voix qui avance pendant l'attente). */
  step?: string;
  /** Arrêté à la demande : « Reprendre la VF doublée » le relance. */
  stopped?: boolean;
  /** Tronçons déjà doublés (jouables). */
  chunks: number;
}

/** Manifeste du doublage, réduit à ce que montre le bandeau. */
export interface DubManifestLite {
  status?: DubBannerState['status'];
  reason?: string;
  progress?: { done: number; total: number };
  step?: string;
  stopped?: boolean;
  chunks?: unknown[];
}

const STATUSES: readonly string[] = ['none', 'waiting', 'running', 'partial', 'ready', 'disabled', 'failed'];

export function toDubBanner(d: DubManifestLite | null | undefined): DubBannerState | null {
  if (!d || typeof d.status !== 'string' || !STATUSES.includes(d.status)) return null;
  return {
    status: d.status,
    reason: d.reason,
    progress: d.progress,
    step: d.step,
    stopped: d.stopped === true,
    chunks: Array.isArray(d.chunks) ? d.chunks.length : 0,
  };
}

export function sameDub(a: DubBannerState | null, b: DubBannerState | null): boolean {
  return (
    a === b ||
    (!!a &&
      !!b &&
      a.status === b.status &&
      a.reason === b.reason &&
      a.step === b.step &&
      a.stopped === b.stopped &&
      a.chunks === b.chunks &&
      a.progress?.done === b.progress?.done &&
      a.progress?.total === b.progress?.total)
  );
}
