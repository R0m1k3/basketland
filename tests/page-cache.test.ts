import { describe, expect, it } from 'vitest';
import { clearPageCache, dropPage, isCacheable, MAX_AGE_MS, MAX_ENTRIES, MAX_ENTRY_CHARS, readPage, writePage } from '@/lib/pageCache';

/** Stockage local simulé ; `quota` : taille totale maximale (caractères). */
function memoryStorage(quota = Infinity) {
  const m = new Map<string, string>();
  return {
    m,
    get length() {
      return m.size;
    },
    key: (i: number) => [...m.keys()][i] ?? null,
    getItem: (k: string) => m.get(k) ?? null,
    setItem: (k: string, v: string) => {
      const used = [...m].reduce((s, [kk, vv]) => s + (kk === k ? 0 : vv.length), 0);
      if (used + v.length > quota) throw new DOMException('plein', 'QuotaExceededError');
      m.set(k, v);
    },
    removeItem: (k: string) => void m.delete(k),
  };
}

describe('cache local des pages (V4)', () => {
  it('relit les dernières données d’une page déjà vue', () => {
    const storage = memoryStorage();
    expect(readPage('/api/pages/home', { storage, spoilers: 'show' })).toBeNull();
    writePage('/api/pages/home', { a: 1 }, { storage, spoilers: 'show' });
    expect(readPage('/api/pages/home', { storage, spoilers: 'show' })).toEqual({ a: 1 });
    writePage('/api/pages/home', { a: 2 }, { storage, spoilers: 'show' });
    expect(readPage('/api/pages/home', { storage, spoilers: 'show' })).toEqual({ a: 2 });
  });

  it('jamais les pages de paramètres, de session ni hors /api/pages', () => {
    for (const u of ['/api/pages/parametres', '/api/pages/session', '/api/account/sessions', '/api/matches/1/stats', '/api/pages/homeX']) {
      expect(isCacheable(u)).toBe(false);
      const storage = memoryStorage();
      writePage(u, { secret: 1 }, { storage, spoilers: 'show' });
      expect(storage.m.size).toBe(0);
    }
    for (const u of ['/api/pages/home', '/api/pages/matchs?d=2026-10-28', '/api/pages/matchs/401909880', '/api/pages/equipes/LAL', '/api/pages/classement', '/api/pages/nba-cup', '/api/pages/euroleague']) {
      expect(isCacheable(u)).toBe(true);
    }
  });

  it('mode « scores masqués » : jamais les données du mode affiché', () => {
    const storage = memoryStorage();
    writePage('/api/pages/home', { score: 101 }, { storage, spoilers: 'show' });
    expect(readPage('/api/pages/home', { storage, spoilers: 'hide' })).toBeNull();
  });

  it('nombre de pages borné : les plus anciennes partent d’abord', () => {
    const storage = memoryStorage();
    for (let i = 0; i < MAX_ENTRIES + 3; i++) writePage(`/api/pages/matchs/${i}`, { i }, { storage, spoilers: 'show', now: 1000 + i });
    expect(readPage('/api/pages/matchs/0', { storage, spoilers: 'show', now: 2000 })).toBeNull();
    expect(readPage('/api/pages/matchs/2', { storage, spoilers: 'show', now: 2000 })).toBeNull();
    expect(readPage('/api/pages/matchs/3', { storage, spoilers: 'show', now: 2000 })).toEqual({ i: 3 });
    expect([...storage.m.keys()].filter((k) => k.startsWith('bl:page:') && !k.endsWith('index'))).toHaveLength(MAX_ENTRIES);
  });

  it('page trop grosse : pas gardée (et l’ancienne version oubliée)', () => {
    const storage = memoryStorage();
    writePage('/api/pages/home', { a: 1 }, { storage, spoilers: 'show' });
    writePage('/api/pages/home', { big: 'x'.repeat(MAX_ENTRY_CHARS) }, { storage, spoilers: 'show' });
    expect(readPage('/api/pages/home', { storage, spoilers: 'show' })).toBeNull();
  });

  it('stockage plein : purge des plus anciennes, sans erreur', () => {
    const storage = memoryStorage(3000);
    for (let i = 0; i < 6; i++) writePage(`/api/pages/matchs/${i}`, { p: 'y'.repeat(800) }, { storage, spoilers: 'show', now: i });
    expect(readPage('/api/pages/matchs/5', { storage, spoilers: 'show', now: 10 })).not.toBeNull();
    expect(readPage('/api/pages/matchs/0', { storage, spoilers: 'show', now: 10 })).toBeNull();
  });

  it('données trop anciennes ignorées', () => {
    const storage = memoryStorage();
    writePage('/api/pages/home', { a: 1 }, { storage, spoilers: 'show', now: 0 });
    expect(readPage('/api/pages/home', { storage, spoilers: 'show', now: MAX_AGE_MS + 1 })).toBeNull();
  });

  it('autre version de l’appli : rien n’est relu, les anciennes clés sont purgées', () => {
    const storage = memoryStorage();
    storage.setItem('bl:page:index', JSON.stringify({ v: 'ancienne', e: [{ k: 'bl:page:ancienne:show:/api/pages/home', t: 1, n: 7 }] }));
    storage.setItem('bl:page:ancienne:show:/api/pages/home', '{"a":1}');
    expect(readPage('/api/pages/home', { storage, spoilers: 'show' })).toBeNull();
    expect(storage.getItem('bl:page:ancienne:show:/api/pages/home')).toBeNull();
  });

  it('dropPage et clearPageCache (déconnexion) ne touchent qu’au cache des pages', () => {
    const storage = memoryStorage();
    storage.setItem('bl:spoilers', 'hide');
    writePage('/api/pages/home', { a: 1 }, { storage, spoilers: 'show' });
    writePage('/api/pages/classement', { b: 1 }, { storage, spoilers: 'show' });
    dropPage('/api/pages/home', { storage, spoilers: 'show' });
    expect(readPage('/api/pages/home', { storage, spoilers: 'show' })).toBeNull();
    expect(readPage('/api/pages/classement', { storage, spoilers: 'show' })).toEqual({ b: 1 });
    clearPageCache(storage);
    expect([...storage.m.keys()]).toEqual(['bl:spoilers']);
  });

  it('stockage indisponible : aucune erreur', () => {
    expect(readPage('/api/pages/home', { storage: null })).toBeNull();
    expect(() => writePage('/api/pages/home', {}, { storage: null })).not.toThrow();
  });
});
