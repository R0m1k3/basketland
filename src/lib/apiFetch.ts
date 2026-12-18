/**
 * Client commun des appels à l'API depuis le navigateur (B13/B14) :
 * - réponse refusée (`!r.ok`) ou illisible : `ApiError`, jamais des données
 *   d'erreur prises pour des données (l'appelant garde son état précédent) ;
 * - 401 (session expirée) : retour à la connexion, avec la page actuelle en
 *   `next`, et cache local des pages vidé ;
 * - serveur injoignable : `ApiError` de statut 0, message en français.
 */
import { clearPageCache } from './pageCache';

export const NETWORK_ERROR = 'Serveur injoignable. Vérifiez votre connexion.';

export class ApiError extends Error {
  constructor(
    /** Statut HTTP ; 0 : serveur injoignable. */
    readonly status: number,
    message: string,
    /** Corps JSON de la réponse d'erreur (message, état…), s'il y en a un. */
    readonly body: Record<string, unknown> | null = null,
  ) {
    super(message);
    this.name = 'ApiError';
  }
}

/** Connexion requise : même cible que `decideAccess` (le paramètre `_rsc` en moins). */
export function goToLogin(): void {
  clearPageCache();
  const { pathname, search } = window.location;
  const params = new URLSearchParams(search);
  params.delete('_rsc');
  const qs = params.toString();
  const target = pathname + (qs ? `?${qs}` : '');
  window.location.replace(target === '/' ? '/login' : `/login?next=${encodeURIComponent(target)}`);
}

export interface ApiOptions extends Omit<RequestInit, 'body'> {
  /** Corps JSON (méthode POST par défaut). */
  json?: unknown;
  /** Sur 401 (par défaut : `goToLogin`). */
  onUnauthorized?: () => void;
}

/** Appel JSON de l'API ; voir l'en-tête du module. */
export async function apiFetch<T>(url: string, opts: ApiOptions = {}): Promise<T> {
  const { json, onUnauthorized, headers, ...rest } = opts;
  const init: RequestInit = {
    cache: 'no-store',
    credentials: 'same-origin',
    ...rest,
    headers: { accept: 'application/json', ...(json !== undefined ? { 'content-type': 'application/json' } : {}), ...(headers as Record<string, string> | undefined) },
  };
  if (json !== undefined) {
    init.method = rest.method ?? 'POST';
    init.body = JSON.stringify(json);
  }
  let res: Response;
  try {
    res = await fetch(url, init);
  } catch (e) {
    if (e instanceof DOMException && e.name === 'AbortError') throw e;
    throw new ApiError(0, NETWORK_ERROR);
  }
  // Corps toujours lu, même en erreur : la requête est alors bien terminée.
  const body = (await res.json().catch(() => null)) as unknown;
  const obj = body !== null && typeof body === 'object' ? (body as Record<string, unknown>) : null;
  if (res.status === 401) {
    (onUnauthorized ?? goToLogin)();
    throw new ApiError(401, 'Session expirée.', obj);
  }
  if (!res.ok) {
    const msg = obj && typeof obj.error === 'string' ? obj.error : obj && typeof obj.message === 'string' ? obj.message : `Erreur ${res.status}`;
    throw new ApiError(res.status, msg, obj);
  }
  if (body === null) throw new ApiError(res.status, `Réponse illisible (${res.status})`);
  return body as T;
}
