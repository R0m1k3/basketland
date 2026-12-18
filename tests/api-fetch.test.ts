import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { apiFetch, ApiError, NETWORK_ERROR } from '@/lib/apiFetch';

/** Réponse JSON simulée. */
function reply(status: number, body: unknown) {
  return new Response(body === undefined ? 'pas du json' : JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });
}

describe('apiFetch (B13/B14)', () => {
  const replace = vi.fn();
  const store = new Map<string, string>();
  beforeEach(() => {
    replace.mockReset();
    store.clear();
    vi.stubGlobal('window', { location: { pathname: '/matchs/42', search: '?_rsc=1&x=2', replace } });
    vi.stubGlobal('localStorage', {
      get length() {
        return store.size;
      },
      key: (i: number) => [...store.keys()][i] ?? null,
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    });
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('renvoie le corps JSON d’une réponse correcte, sans cache HTTP et avec le cookie', async () => {
    const f = vi.fn().mockResolvedValue(reply(200, { a: 1 }));
    vi.stubGlobal('fetch', f);
    await expect(apiFetch('/api/x')).resolves.toEqual({ a: 1 });
    expect(f.mock.calls[0][1]).toMatchObject({ cache: 'no-store', credentials: 'same-origin' });
  });

  it('envoie un corps JSON en POST', async () => {
    const f = vi.fn().mockResolvedValue(reply(200, { ok: true }));
    vi.stubGlobal('fetch', f);
    await apiFetch('/api/y', { json: { action: 'start' } });
    const init = f.mock.calls[0][1] as RequestInit;
    expect(init.method).toBe('POST');
    expect(init.body).toBe('{"action":"start"}');
    expect((init.headers as Record<string, string>)['content-type']).toBe('application/json');
  });

  it('lève une ApiError sur !r.ok, avec le message et le corps du serveur', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(reply(500, { error: 'base verrouillée', commentary: { status: 'failed' } })));
    const e = await apiFetch('/api/x').catch((x: unknown) => x);
    expect(e).toBeInstanceOf(ApiError);
    expect((e as ApiError).status).toBe(500);
    expect((e as ApiError).message).toBe('base verrouillée');
    expect((e as ApiError).body).toMatchObject({ commentary: { status: 'failed' } });
    expect(replace).not.toHaveBeenCalled();
  });

  it('message par défaut quand l’erreur n’a pas de corps lisible', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(reply(502, undefined)));
    await expect(apiFetch('/api/x')).rejects.toMatchObject({ status: 502, message: 'Erreur 502' });
  });

  it('réponse correcte mais illisible : erreur, pas des données vides', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(reply(200, undefined)));
    await expect(apiFetch('/api/x')).rejects.toBeInstanceOf(ApiError);
  });

  it('serveur injoignable : statut 0, message en français', async () => {
    vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new TypeError('Failed to fetch')));
    await expect(apiFetch('/api/x')).rejects.toMatchObject({ status: 0, message: NETWORK_ERROR });
  });

  it('401 : retour à /login avec la page actuelle (sans _rsc) et cache des pages vidé', async () => {
    store.set('bl:page:dev:show:/api/pages/home', '{}');
    store.set('bl:spoilers', 'hide');
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(reply(401, { error: 'non connecté' })));
    await expect(apiFetch('/api/x')).rejects.toMatchObject({ status: 401 });
    expect(replace).toHaveBeenCalledWith(`/login?next=${encodeURIComponent('/matchs/42?x=2')}`);
    expect([...store.keys()]).toEqual(['bl:spoilers']);
  });

  it('401 : gestion propre à l’appelant si demandée', async () => {
    const onUnauthorized = vi.fn();
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(reply(401, {})));
    await expect(apiFetch('/api/x', { onUnauthorized })).rejects.toMatchObject({ status: 401 });
    expect(onUnauthorized).toHaveBeenCalledOnce();
    expect(replace).not.toHaveBeenCalled();
  });
});
