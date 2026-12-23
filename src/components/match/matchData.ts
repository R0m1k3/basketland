/**
 * Données de la fiche d'un match chargées à part (V6) :
 * - statistiques (`GET /api/matches/<id>/stats`) demandées dès l'ouverture
 *   de la fiche, en même temps que ses données, et reprises par l'onglet ;
 * - actions de jeu (`GET /api/pages/matchs/<id>/actions`), lues seulement à
 *   l'ouverture de l'onglet « Actions » ou du fil du match dans la relecture.
 */
import { apiFetch } from '@/lib/apiFetch';

/** Une demande anticipée n'est reprise que si elle est récente. */
const PREFETCH_TTL_MS = 30_000;

const pending = new Map<string, { at: number; p: Promise<unknown> }>();

function statsUrl(matchId: number | string): string {
  return `/api/matches/${matchId}/stats`;
}

/** Lance la lecture des stats de `matchId` (identifiant brut de l'URL). */
export function prefetchStats(matchId: string): void {
  if (!/^\d+$/.test(matchId)) return;
  const url = statsUrl(Number(matchId));
  const p = apiFetch<unknown>(url);
  // Jamais de rejet non suivi si l'onglet ne la reprend pas.
  p.catch(() => undefined);
  pending.set(url, { at: Date.now(), p });
}

/** Stats de `matchId` : la demande anticipée si elle est récente, sinon une nouvelle. */
export function loadStats<T>(matchId: number, fresh = false): Promise<T> {
  const url = statsUrl(matchId);
  const pre = pending.get(url);
  pending.delete(url);
  if (!fresh && pre && Date.now() - pre.at < PREFETCH_TTL_MS) return pre.p as Promise<T>;
  return apiFetch<T>(url);
}

/** Actions de jeu traduites du match (onglet « Actions »). */
export async function loadActions<T>(matchId: number, signal?: AbortSignal): Promise<T[]> {
  const d = await apiFetch<{ plays?: T[] }>(`/api/pages/matchs/${matchId}/actions`, { signal });
  return Array.isArray(d.plays) ? d.plays : [];
}
