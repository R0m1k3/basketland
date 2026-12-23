import { describe, expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { suggestions, withSuggestions } from '../src/components/settings/nbaReadings';

describe('Lectures NBA à écouter', () => {
  it('propose les deux voix pour chaque comparaison, avec des règles compatibles', () => {
    expect(suggestions.length).toBeGreaterThan(1);
    for (const { clip, name, reading } of suggestions) {
      expect(clip).toMatch(/^[a-z-]+$/);
      expect(name).toMatch(/^\p{L}[\p{L}\p{M}0-9 .’'‑-]{0,62}[\p{L}\p{M}0-9]$/u);
      expect(reading).toMatch(/^\p{L}[\p{L}\p{M} ’'‑-]{0,63}$/u);
      for (const gender of ['male', 'female']) {
        expect(existsSync(`public/prononciations/${clip}-${gender}.mp3`)).toBe(true);
      }
    }
    expect(withSuggestions('').added).toBe(suggestions.length);
  });

  it('garde le texte saisi et reconnaît les variantes d’écriture du même nom', () => {
    const list = 'Wemby = Ouèm-bi\n  JALEN   brunson = Mon choix\nNikola Jokic\u0301 = Nicolas';
    const choices = [
      { name: 'Jalen Brunson', reading: 'Autre', clip: 'jalen' },
      { name: 'Nikola Jokić', reading: 'Autre', clip: 'nikola' },
      { name: 'Brunson', reading: 'Branseune', clip: 'brunson' },
    ];
    const result = withSuggestions(list, choices);
    expect(result).toEqual({ text: `${list}\nBrunson = Branseune`, added: 1, tooLong: false });
    expect(withSuggestions(result.text, choices).added).toBe(0);
    expect(withSuggestions(list + '\n', choices)).toEqual(result);
  });

  it('ne fait aucun ajout partiel au-delà de la capacité du champ', () => {
    const list = 'a'.repeat(1999);
    expect(withSuggestions(list)).toEqual({ text: list, added: 0, tooLong: true });
    const first = withSuggestions('', suggestions.slice(0, 1));
    const prefix = 'a'.repeat(1999 - first.text.length);
    expect(withSuggestions(prefix, suggestions.slice(0, 1)).text).toHaveLength(2000);
  });
});
