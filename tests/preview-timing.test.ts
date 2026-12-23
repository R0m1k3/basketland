import { describe, expect, it } from 'vitest';
import { decimal, readTiming, timingMessage } from '../src/components/settings/previewTiming';

describe('Essai oral avant correction des sous-titres', () => {
  const normal = { duration: 2, slot: 2.45, tempo: 1, overrun: false, track: false };

  it('lit le calage renvoyé en même temps que le WAV', () => {
    expect(readTiming(JSON.stringify(normal))).toEqual(normal);
    expect(timingMessage(normal)).toContain('2,00 s de voix pour 2,45 s disponibles');
    expect(timingMessage(normal)).toContain('à vitesse normale');
  });

  it('garde la prise lisible sans inventer de durée si un proxy retire ou modifie les informations', () => {
    for (const raw of [null, '', '[]', 'null', '}', '1', 'un message']) expect(readTiming(raw)).toBeNull();
    for (const diff of [{ duration: 0 }, { duration: '5' }, { slot: -1 }, { tempo: 2 }, { tempo: 0 },
      { track: null }, { overrun: 'false' }, { slot: Infinity }]) {
      expect(readTiming(JSON.stringify({ ...normal, ...diff }))).toBeNull();
    }
  });

  it('propose le tempo mesuré dans la fenêtre disponible', () => {
    expect(decimal(1.256)).toBe('1,26');
    expect(timingMessage({ ...normal, duration: 2.94, tempo: 1.2 })).toContain('accélérer cette phrase à ×1,20');
  });

  it('avertit du dépassement même quand la voix est déjà accélérée au maximum', () => {
    const long = { ...normal, duration: 4.5, tempo: 1.3, overrun: true, track: true };
    expect(readTiming(JSON.stringify(long))).toEqual(long);
    expect(timingMessage(long)).toContain('risque de déborder');
  });
});
