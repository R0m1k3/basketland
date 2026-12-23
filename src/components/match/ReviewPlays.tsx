'use client';

import { useEffect, useMemo, useState } from 'react';
import type { PlayPosition } from '@/components/MatchClient';
import { fmtTime, periodName } from './format';
import { loadActions } from './matchData';
import { nearbyPlays } from './nearbyPlays';
import type { PlayItem } from './PlayByPlay';
import type { Playback } from './playback';
import { useNoSpoil } from './spoiler';

interface Props {
  matchId: number;
  positions: PlayPosition[];
  awayAbbr: string;
  homeAbbr: string;
  start: number;
  end: number;
  playback: Playback;
}

/** Uniquement un appui à la relecture. Le calage approximatif ne doit
 * jamais modifier la traduction ou le brouillon de l’administrateur. */
export default function ReviewPlays({ matchId, positions, awayAbbr, homeAbbr, start, end, playback }: Props) {
  const hidden = useNoSpoil();
  const [open, setOpen] = useState(false);
  const [plays, setPlays] = useState<PlayItem[] | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    if (!open || hidden || plays || failed) return;
    const controller = new AbortController();
    const { signal } = controller;
    void loadActions<PlayItem>(matchId, signal).then(
      (items) => { if (!signal.aborted) setPlays(items); },
      () => { if (!signal.aborted) setFailed(true); },
    );
    return () => controller.abort();
  }, [open, hidden, plays, failed, matchId]);

  const nearby = useMemo(() => open && !hidden && plays ? nearbyPlays(positions, plays, start, end) : [],
    [open, hidden, positions, plays, start, end]);

  function content() {
    if (hidden) return <p>Les scores sont masqués. Affichez-les sur la fiche du match pour consulter les actions.</p>;
    if (failed) return (
      <div role="alert">
        Impossible de charger les actions.{' '}
        <button type="button" className="btn-ghost" onClick={() => setFailed(false)}>Réessayer</button>
      </div>
    );
    if (!plays) return <p role="status">Chargement des actions…</p>;
    if (!nearby.length) return <p>Aucune action calée à proximité de cette phrase.</p>;
    return <>
      <p>Le calage est estimé. Vérifiez le jeu à l’image avant de corriger le texte.</p>
      <ol className="space-y-3">
        {nearby.map(({ play, time }) => (
          <li key={play.seq}>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <span>{periodName(play.period)} · {play.clock}</span>
              {play.away != null && play.home != null && (
                <span className="spoil-show num font-semibold text-paper">{awayAbbr} {play.away} – {play.home} {homeAbbr}</span>
              )}
              <button type="button" className="btn px-2.5 text-xs" onClick={() => playback.replayLine(time, false)}>
                VO à {fmtTime(time)}
              </button>
            </div>
            <p className="break-words text-sm text-paper">{play.text}</p>
          </li>
        ))}
      </ol>
    </>;
  }

  return (
    <details className="panel-soft min-w-0 p-3 text-xs text-paper-dim" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary className="cursor-pointer font-semibold text-paper">Vérifier dans le fil du match</summary>
      {open && <div className="mt-2 space-y-2 leading-relaxed">{content()}</div>}
    </details>
  );
}
