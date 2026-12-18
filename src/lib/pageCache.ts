/**
 * Dernières données connues des pages (V4), dans le stockage local du
 * navigateur : une page déjà vue s'affiche tout de suite, avant la réponse
 * du serveur qui la remplace ensuite.
 *
 * - seules les pages publiques du site sont gardées (liste `CACHEABLE`) :
 *   jamais les paramètres, l'administration, la session ni les routes hors
 *   `/api/pages/` ;
 * - clé = version de l'appli + mode « scores masqués » + chemin : une
 *   nouvelle version ou un autre mode ne relit jamais d'anciennes données
 *   (aucun score montré en mode masqué) ;
 * - taille bornée : `MAX_ENTRY_CHARS` par page, `MAX_ENTRIES` pages et
 *   `MAX_TOTAL_CHARS` au total, les plus anciennes purgées d'abord ; données
 *   de plus de `MAX_AGE_MS` ignorées ;
 * - vidé à la déconnexion et à l'arrivée sur la page de connexion.
 *
 * Toute erreur du stockage (désactivé, plein, navigation privée) est
 * silencieuse : la page se charge alors comme avant.
 */

/** Préfixe de toutes les clés du cache (index compris). */
export const PAGE_CACHE_PREFIX = 'bl:page:';
const INDEX_KEY = `${PAGE_CACHE_PREFIX}index`;

export const MAX_ENTRIES = 12;
export const MAX_ENTRY_CHARS = 200_000;
export const MAX_TOTAL_CHARS = 1_200_000;
export const MAX_AGE_MS = 7 * 24 * 3600_000;

/** Version de l'interface (fixée au `next build`). */
export const APP_BUILD = process.env.NEXT_PUBLIC_APP_BUILD || 'dev';

/** Données de page gardées : chemin exact ou préfixe suivi de `/` ou `?`. */
const CACHEABLE = ['/api/pages/home', '/api/pages/matchs', '/api/pages/equipes', '/api/pages/classement', '/api/pages/nba-cup', '/api/pages/euroleague'];

export function isCacheable(url: string): boolean {
  return CACHEABLE.some((p) => url === p || url.startsWith(`${p}/`) || url.startsWith(`${p}?`));
}

type Storage = Pick<globalThis.Storage, 'getItem' | 'setItem' | 'removeItem' | 'key' | 'length'>;
type Entry = { k: string; t: number; n: number };
type Index = { v: string; e: Entry[] };

function defaultStorage(): Storage | null {
  try {
    return typeof localStorage === 'undefined' ? null : localStorage;
  } catch {
    return null;
  }
}

/** Mode « scores masqués » du cookie `bl_spoilers` (comme le serveur). */
export function spoilerModeFromCookie(): 'show' | 'hide' {
  if (typeof document === 'undefined') return 'show';
  return /(?:^|;\s*)bl_spoilers=hide(?:;|$)/.test(document.cookie) ? 'hide' : 'show';
}

function entryKey(url: string, spoilers: string): string {
  return `${PAGE_CACHE_PREFIX}${APP_BUILD}:${spoilers}:${url}`;
}

function readIndex(s: Storage): Index {
  try {
    const raw = s.getItem(INDEX_KEY);
    const idx = raw ? (JSON.parse(raw) as Index) : null;
    if (idx && idx.v === APP_BUILD && Array.isArray(idx.e)) return idx;
  } catch {
    /* index illisible : repris de zéro */
  }
  // Autre version (ou rien) : tout ce qui porte le préfixe part.
  clearPageCache(s);
  return { v: APP_BUILD, e: [] };
}

function writeIndex(s: Storage, idx: Index): void {
  try {
    s.setItem(INDEX_KEY, JSON.stringify(idx));
  } catch {
    /* stockage plein : l'index sera refait au prochain passage */
  }
}

/** Dernières données connues de `url`, ou `null`. */
export function readPage<T>(url: string, opts: { spoilers?: string; now?: number; storage?: Storage | null } = {}): T | null {
  const raw = readPageRaw(url, opts);
  try {
    return raw === null ? null : (JSON.parse(raw) as T);
  } catch {
    return null;
  }
}

/** Texte JSON des dernières données connues de `url`, ou `null`. */
export function readPageRaw(url: string, opts: { spoilers?: string; now?: number; storage?: Storage | null } = {}): string | null {
  const s = opts.storage === undefined ? defaultStorage() : opts.storage;
  if (!s || !isCacheable(url)) return null;
  try {
    const k = entryKey(url, opts.spoilers ?? spoilerModeFromCookie());
    const idx = readIndex(s);
    const e = idx.e.find((x) => x.k === k);
    if (!e) return null;
    if ((opts.now ?? Date.now()) - e.t > MAX_AGE_MS) {
      s.removeItem(k);
      writeIndex(s, { v: idx.v, e: idx.e.filter((x) => x !== e) });
      return null;
    }
    return s.getItem(k);
  } catch {
    return null;
  }
}

/** Garde `data` comme dernières données connues de `url` (bornes et purge). */
export function writePage(url: string, data: unknown, opts: { spoilers?: string; now?: number; storage?: Storage | null } = {}): void {
  const s = opts.storage === undefined ? defaultStorage() : opts.storage;
  if (!s || !isCacheable(url)) return;
  try {
    const k = entryKey(url, opts.spoilers ?? spoilerModeFromCookie());
    const raw = JSON.stringify(data);
    const idx = readIndex(s);
    let e = idx.e.filter((x) => x.k !== k);
    if (raw.length > MAX_ENTRY_CHARS) {
      s.removeItem(k);
      writeIndex(s, { v: idx.v, e });
      return;
    }
    e.push({ k, t: opts.now ?? Date.now(), n: raw.length });
    // Les plus anciennes d'abord, jusqu'à rentrer dans les bornes.
    e.sort((a, b) => a.t - b.t);
    let total = e.reduce((sum, x) => sum + x.n, 0);
    while (e.length > MAX_ENTRIES || total > MAX_TOTAL_CHARS) {
      const old = e.shift()!;
      total -= old.n;
      s.removeItem(old.k);
    }
    for (;;) {
      try {
        s.setItem(k, raw);
        break;
      } catch {
        // Stockage plein (autres données du site) : on libère la plus ancienne.
        const old = e.find((x) => x.k !== k);
        if (!old) {
          e = e.filter((x) => x.k !== k);
          break;
        }
        e = e.filter((x) => x !== old);
        s.removeItem(old.k);
      }
    }
    writeIndex(s, { v: idx.v, e });
  } catch {
    /* stockage indisponible : rien n'est gardé */
  }
}

/** Oublie les données de `url` (page devenue introuvable). */
export function dropPage(url: string, opts: { spoilers?: string; storage?: Storage | null } = {}): void {
  const s = opts.storage === undefined ? defaultStorage() : opts.storage;
  if (!s) return;
  try {
    const k = entryKey(url, opts.spoilers ?? spoilerModeFromCookie());
    s.removeItem(k);
    const idx = readIndex(s);
    writeIndex(s, { v: idx.v, e: idx.e.filter((x) => x.k !== k) });
  } catch {
    /* rien */
  }
}

/** Vide tout le cache des pages (déconnexion, session expirée). */
export function clearPageCache(storage?: Storage | null): void {
  const s = storage === undefined ? defaultStorage() : storage;
  if (!s) return;
  try {
    const keys: string[] = [];
    for (let i = 0; i < s.length; i++) {
      const k = s.key(i);
      if (k?.startsWith(PAGE_CACHE_PREFIX)) keys.push(k);
    }
    for (const k of keys) s.removeItem(k);
  } catch {
    /* rien */
  }
}
