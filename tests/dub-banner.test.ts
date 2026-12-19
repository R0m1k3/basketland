import { afterEach, describe, expect, it, vi } from 'vitest';
import { sameDub, toDubBanner } from '@/components/match/dubBanner';
import { playNative, type NativePlayRequest } from '@/lib/appBridge';

describe('bandeau de la VF doublée', () => {
  it('réduit le manifeste à ce que montre le bandeau', () => {
    const d = toDubBanner({ status: 'running', progress: { done: 2, total: 9 }, step: 'synthèse', chunks: [{}, {}] });
    expect(d).toEqual({ status: 'running', reason: undefined, progress: { done: 2, total: 9 }, step: 'synthèse', stopped: false, chunks: 2 });
  });

  it('ignore un manifeste sans statut connu', () => {
    expect(toDubBanner(null)).toBeNull();
    expect(toDubBanner({})).toBeNull();
    expect(toDubBanner({ status: 'bizarre' as never })).toBeNull();
  });

  it('compare deux états sans tenir compte de l’identité', () => {
    const a = toDubBanner({ status: 'partial', progress: { done: 1, total: 4 }, chunks: [{}] });
    const b = toDubBanner({ status: 'partial', progress: { done: 1, total: 4 }, chunks: [{}] });
    const c = toDubBanner({ status: 'partial', progress: { done: 2, total: 4 }, chunks: [{}] });
    expect(sameDub(a, b)).toBe(true);
    expect(sameDub(a, c)).toBe(false);
    expect(sameDub(null, a)).toBe(false);
    expect(sameDub(null, null)).toBe(true);
  });
});

describe('lecteur natif : VF doublée', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('transmet l’adresse absolue du manifeste dans la requête', () => {
    let sent = '';
    vi.stubGlobal('window', { BasketLandApp: { playNative: (j: string) => (sent = j) } });
    const req: NativePlayRequest = {
      url: 'https://land.example/api/video/1/master.m3u8',
      kind: 'hls',
      position: 12,
      vtt: '',
      subScale: 1,
      dub: 'https://land.example/api/matches/42/dub',
    };
    expect(playNative(req, () => undefined)).toBe(true);
    expect(JSON.parse(sent).dub).toBe('https://land.example/api/matches/42/dub');
  });

  it('omet le champ quand la VF doublée n’est pas choisie', () => {
    let sent = '';
    vi.stubGlobal('window', { BasketLandApp: { playNative: (j: string) => (sent = j) } });
    playNative({ url: 'https://x/y.mp4', kind: 'mp4', position: 0, vtt: '', subScale: 1 }, () => undefined);
    expect('dub' in JSON.parse(sent)).toBe(false);
  });
});
