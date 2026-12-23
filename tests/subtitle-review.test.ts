import { describe, expect, it, vi } from 'vitest';
import { Playback } from '../src/components/match/playback';
import { reviewMatches } from '../src/components/match/reviewSearch';
import { nearbyPlays } from '../src/components/match/nearbyPlays';
import type { PlayItem } from '../src/components/match/PlayByPlay';

describe('Actions proches de la phrase en relecture', () => {
  const action = (seq: number, patch: Partial<PlayItem> = {}): PlayItem => ({
    seq, period: 1, clock: '11:20', text: 'Panier à deux points.', team: 'NYK',
    home: null, away: null, pts: 2, key: false, type: 'play', ...patch,
  });
  const plays = [action(1), action(2), action(3), action(4), action(5)];

  it('inclut le début du replay et les bornes, sans révéler la suite du match', () => {
    expect(nearbyPlays([[1, 0], [2, 15], [3, 15.01]], plays, 12, 15))
      .toEqual([{ play: plays[0], time: 0 }, { play: plays[1], time: 15 }]);
    expect(nearbyPlays([[1, 0], [3, 9.99], [4, 17]], plays, 22, 23))
      .toEqual([{ play: plays[3], time: 17 }]);
  });

  it('ignore les périodes, les textes vides et les actions sans position exacte', () => {
    expect(nearbyPlays([[1, 1], [3, 3], [4, 4]],
      [action(1, { type: 'period' }), action(2), action(3, { text: ' ' })], 2, 5)).toEqual([]);
  });

  it('retient les trois actions les plus proches et les présente dans l’ordre vidéo', () => {
    const result = nearbyPlays([[1, 10], [2, 5], [3, 11], [4, 10], [5, 9]], plays, 10, 12);
    expect(result.map(({ play }) => play.seq)).toEqual([5, 1, 4]);
  });

  it('ne duplique pas une action si plusieurs repères portent le même numéro', () => {
    const result = nearbyPlays([[2, 3], [2, 3]], [...plays, action(2)], 3, 6);
    expect(result).toEqual([{ play: plays[1], time: 3 }]);
  });

  it('écarte les dates invalides', () => {
    expect(nearbyPlays([[1, -1], [2, NaN], [3, Infinity]], plays, 0, 4)).toEqual([]);
    expect(nearbyPlays([[1, 0]], plays, 3, 2)).toEqual([]);
    expect(nearbyPlays([[1, 0]], plays, 0, NaN)).toEqual([]);
  });
});

const lines = [
  { en: 'One more for Jokic.', fr: 'Encore un pour Jokić.' },
  { en: 'The score is 104–99.', fr: 'Le score est de 104 à 99.' },
  { en: 'Inside, Jokic draws his fourth.', fr: 'Jokić provoque sa 4e faute.' },
  { en: 'Four shots from the corner.', fr: null },
  { en: '2:18 left.', fr: 'Il reste 2 min 18 s.' },
];

describe('Recherche dans les sous-titres du match', () => {
  it('conserve les indices y compris pour les lignes sans traduction', () => {
    expect(reviewMatches(lines, '', false)).toEqual([0, 1, 2, 3, 4]);
    expect(reviewMatches(lines, 'corner', false)).toEqual([3]);
    expect(reviewMatches(lines, 'rien de tel', false)).toEqual([]);
  });

  it('retrouve une graphie accentuée et des termes dans les deux langues', () => {
    expect(reviewMatches(lines, 'JOKIĆ', false)).toEqual([0, 2]);
    expect(reviewMatches(lines, 'jokic   FAUTE', false)).toEqual([2]);
    expect(reviewMatches(lines, 'inside faute', false)).toEqual([2]);
  });

  it('isole les chiffres écrits, avec ou sans recherche', () => {
    expect(reviewMatches(lines, '', true)).toEqual([1, 2, 4]);
    expect(reviewMatches(lines, 'jokic', true)).toEqual([2]);
    expect(reviewMatches(lines, 'corner', true)).toEqual([]);
  });

  it('sépare le chrono, le score et un chiffre isolé', () => {
    expect(reviewMatches(lines, '104-99', false)).toEqual([1]);
    expect(reviewMatches(lines, '4', false)).toEqual([2]);
    expect(reviewMatches(lines, '2:18', false)).toEqual([4]);
  });
});

describe('Réécoute dans le lecteur courant', () => {
  it('passe de la VO à la VF dans le geste utilisateur et repart du même instant', () => {
    const playback = new Playback();
    const seek = vi.spyOn(playback, 'seek');
    const language = vi.fn();
    playback.onReviewVoice(language);
    playback.replayLine(13, false);
    playback.replayLine(13, true);
    expect(language.mock.calls).toEqual([[false], [true]]);
    expect(seek.mock.calls).toEqual([[11.5, true], [11.5, true]]);
  });

  it('ne transmet plus les gestes au lecteur précédent et ne remonte pas avant zéro', () => {
    const playback = new Playback();
    const seek = vi.spyOn(playback, 'seek');
    const previous = vi.fn();
    const current = vi.fn();
    const detachOld = playback.onReviewVoice(previous);
    const detachCurrent = playback.onReviewVoice(current);
    detachOld();
    playback.replayLine(0.5, true);
    detachCurrent();
    playback.replayLine(0.5, false);
    expect(previous).not.toHaveBeenCalled();
    expect(current.mock.calls).toEqual([[true]]);
    expect(seek).toHaveBeenCalledWith(0, true);
  });
});
