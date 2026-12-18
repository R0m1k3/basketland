'use client';

/**
 * Données des pages (étape 8b) : chaque page est un fichier statique qui lit
 * ses données dans `GET /api/pages/…` (serveur Rust, voir
 * docs/migration-rust.md, « Données des pages »).
 *
 * - 401 (session expirée depuis le chargement) : retour à la connexion, avec
 *   la page actuelle en `next`, comme le faisait le middleware (`apiFetch`) ;
 * - 404 : interface « introuvable » de Next (`notFound()` d'avant) ;
 * - `reload()` remplace `router.refresh()`, sans effet sur une page
 *   statique : les données sont relues, l'affichage reste en place pendant
 *   ce temps et les composants client gardent leur état ;
 * - V4 : une page déjà vue s'affiche tout de suite avec ses dernières données
 *   connues (stockage local, voir `@/lib/pageCache`), remplacées dès la
 *   réponse du serveur ; au tout premier passage, un squelette.
 */
import { createContext, Fragment, useCallback, useContext, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import NotFound from '@/app/not-found';
import { apiFetch, ApiError } from '@/lib/apiFetch';
import { dropPage, readPageRaw, writePage } from '@/lib/pageCache';

export { goToLogin } from '@/lib/apiFetch';

type Loaded<T> = { url: string; data: T };

type State<T> =
  | { kind: 'loading' }
  /** `cached` : dernières données connues, la réponse du serveur est attendue. */
  | { kind: 'ready'; loaded: Loaded<T>; cached: boolean }
  | { kind: 'not-found' }
  | { kind: 'error'; message: string };

// Lecture du cache avant le premier affichage (pas de squelette entrevu),
// sans avertissement lors du rendu de l'export statique.
const useBeforePaint = typeof window === 'undefined' ? useEffect : useLayoutEffect;

const ReloadContext = createContext<() => void>(() => {});

/** Relit les données de la page affichée (à la place de `router.refresh()`). */
export function useReloadPage(): () => void {
  return useContext(ReloadContext);
}

/**
 * Données de `url`. Quand `url` change (autre jour, autre match), l'ancien
 * affichage reste jusqu'à l'arrivée des nouvelles données, comme une
 * navigation de Next vers une page serveur, sauf si la nouvelle page a des
 * données connues : elles s'affichent tout de suite. En cas d'erreur, ce qui
 * est affiché pour cette page reste.
 */
export function usePageData<T>(url: string): { state: State<T>; reload: () => void; retry: () => void } {
  const [state, setState] = useState<State<T>>({ kind: 'loading' });
  const seq = useRef(0);
  const current = useRef(url);
  current.current = url;
  /** Données connues affichées (texte JSON), en attente de la réponse. */
  const cachedRaw = useRef<{ url: string; raw: string } | null>(null);

  const load = useCallback(async (target: string, quiet: boolean) => {
    const n = ++seq.current;
    try {
      const data = await apiFetch<T>(target);
      if (n !== seq.current) return;
      // Réponse identique aux données connues déjà affichées : pas de second
      // rendu (coûteux sur TV), rien à réécrire.
      const shown = cachedRaw.current;
      cachedRaw.current = null;
      if (shown !== null && shown.url === target && shown.raw === JSON.stringify(data)) return;
      setState({ kind: 'ready', loaded: { url: target, data }, cached: false });
      // Écriture après l'affichage : rien de plus sur le chemin critique.
      setTimeout(() => writePage(target, data), 0);
    } catch (e) {
      if (n !== seq.current) return;
      // Session expirée : `apiFetch` renvoie déjà à la connexion.
      if (e instanceof ApiError && e.status === 401) return;
      if (e instanceof ApiError && e.status === 404) {
        dropPage(target);
        setState({ kind: 'not-found' });
        return;
      }
      // Rechargement en arrière-plan : on garde ce qui est affiché.
      if (quiet) return;
      const message = e instanceof Error ? e.message : String(e);
      // Données connues de cette page à l'écran : elles restent.
      setState((prev) => (prev.kind === 'ready' && prev.loaded.url === target ? prev : { kind: 'error', message }));
    }
  }, []);

  useBeforePaint(() => {
    const raw = readPageRaw(url);
    let cached: T | null = null;
    try {
      cached = raw === null ? null : (JSON.parse(raw) as T);
    } catch {
      /* illisible : comme absent */
    }
    cachedRaw.current = cached === null || raw === null ? null : { url, raw };
    if (cached !== null) setState({ kind: 'ready', loaded: { url, data: cached }, cached: true });
  }, [url]);

  useEffect(() => {
    void load(url, false);
  }, [url, load]);

  const reload = useCallback(() => {
    void load(current.current, true);
  }, [load]);
  const retry = useCallback(() => {
    void load(current.current, false);
  }, [load]);

  return { state, reload, retry };
}

/**
 * Tout premier chargement (aucune donnée connue) : squelette de la page,
 * blocs gris sans contenu, à la place du cadre vide.
 */
export function PageSkeleton() {
  return (
    <div aria-busy="true" aria-label="Chargement de la page" className="min-h-[60vh] space-y-6 sm:space-y-8">
      <div className="space-y-3">
        <div className="h-3 w-28 animate-pulse rounded-full bg-ink-800" />
        <div className="h-8 w-64 max-w-full animate-pulse rounded-lg bg-ink-800" />
      </div>
      <div className="panel h-48 animate-pulse bg-ink-850/80 sm:h-64" />
      <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
        {[0, 1, 2].map((i) => (
          <div key={i} className="panel h-28 animate-pulse bg-ink-850/80" />
        ))}
      </div>
    </div>
  );
}

function LoadFailed({ message, retry }: { message: string; retry: () => void }) {
  return (
    <div className="panel-soft flex flex-col items-center gap-4 px-6 py-14 text-center" role="alert">
      <p className="max-w-md text-paper-mute">Impossible de charger la page : {message}</p>
      <button type="button" className="btn" onClick={retry}>
        Réessayer
      </button>
    </div>
  );
}

/**
 * Charge `url` et rend `children(data)`. Le contenu est remonté à chaque
 * nouvelle URL (autre match, autre jour…), comme le segment d'une page
 * serveur de Next ; il reste monté lors d'un `reload()` et quand la réponse
 * du serveur remplace les données connues.
 */
export function PageData<T>({ url, children }: { url: string; children: (data: T) => ReactNode }) {
  const { state, reload, retry } = usePageData<T>(url);
  if (state.kind === 'loading') return <PageSkeleton />;
  if (state.kind === 'not-found') {
    // `noindex` : posé par Next lui-même avec un vrai 404 (fichier 404.html).
    return (
      <>
        <meta name="robots" content="noindex" />
        <NotFound />
      </>
    );
  }
  if (state.kind === 'error') return <LoadFailed message={state.message} retry={retry} />;
  return (
    <ReloadContext.Provider value={reload}>
      <Fragment key={state.loaded.url}>{children(state.loaded.data)}</Fragment>
    </ReloadContext.Provider>
  );
}

/**
 * Titre (gabarit `'%s · BasketLand'` du layout) et description d'une page
 * dont les métadonnées dépendent des données (ex-`generateMetadata`). Au
 * démontage, les valeurs précédentes reviennent, sauf si la page suivante a
 * déjà posé les siennes.
 */
export function useDocumentMeta(title: string | null, description?: string | null): void {
  useEffect(() => {
    if (title === null) return;
    const prevTitle = document.title;
    const full = `${title} · BasketLand`;
    document.title = full;
    const meta = description ? document.querySelector<HTMLMetaElement>('meta[name="description"]') : null;
    const prevDesc = meta?.content;
    if (meta && description) meta.content = description;
    return () => {
      if (document.title === full) document.title = prevTitle;
      if (meta && prevDesc !== undefined && meta.content === description) meta.content = prevDesc;
    };
  }, [title, description]);
}
