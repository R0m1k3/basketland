import { afterEach, expect, it, vi } from 'vitest';
import { createAudioContext } from '../src/components/match/useDubPlayer';

afterEach(() => vi.unstubAllGlobals());

it('demande au navigateur un tampon adapté à la lecture continue', () => {
  const AudioContext = vi.fn();
  vi.stubGlobal('window', { AudioContext });
  createAudioContext();
  expect(AudioContext).toHaveBeenCalledWith({ latencyHint: 'playback' });
});

it('garde la lecture sur un ancien WebKit sans options', () => {
  const webkitAudioContext = vi.fn(function (options?: unknown) {
    if (options) throw new TypeError();
  });
  vi.stubGlobal('window', { webkitAudioContext });
  createAudioContext();
  expect(webkitAudioContext.mock.calls).toEqual([[{ latencyHint: 'playback' }], []]);
});

it('ne réessaie pas quand la création du contexte est refusée', () => {
  const AudioContext = vi.fn(function () { throw new Error('refus'); });
  vi.stubGlobal('window', { AudioContext });
  expect(createAudioContext).toThrow('refus');
  expect(AudioContext).toHaveBeenCalledTimes(1);
});
