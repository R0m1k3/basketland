'use client';

import { useEffect, useRef, useState } from 'react';
import VoiceAudio from './VoiceAudio';
import type { Playback } from '@/components/match/playback';
import { decimal, readTiming, timingMessage, type PreviewTiming } from './previewTiming';

type Props = { gender: string } & (
  | { rule: string; draft?: never }
  | { rule?: never; draft: {
    url: string; playback: Playback; seq: number; revision: string; fr: string;
    onStale: (message: string) => void;
  } }
);

/** L'essai change de clé avec le texte ou la voix. Le démontage interrompt
 * la requête et libère le WAV même si l'on quitte la page pendant le calcul. */
export default function VoiceSample({ rule, gender, draft }: Props) {
  const active = useRef<AbortController | null>(null);
  const blobUrl = useRef<string | null>(null);
  const player = useRef<HTMLDivElement>(null);
  const playback = draft?.playback;
  const [busy, setBusy] = useState(false);
  const [url, setUrl] = useState('');
  const [error, setError] = useState('');
  const [timing, setTiming] = useState<PreviewTiming | null>(null);
  useEffect(() => () => {
    active.current?.abort();
    if (blobUrl.current) URL.revokeObjectURL(blobUrl.current);
  }, []);
  useEffect(() => {
    if (!playback || !url) return;
    function stopIfVideoStarts(event: Event) {
      if (event.target === playback?.element) player.current?.querySelector('audio')?.pause();
    }
    document.addEventListener('play', stopIfVideoStarts, true);
    return () => document.removeEventListener('play', stopIfVideoStarts, true);
  }, [playback, url]);

  function listenAt(speed: number) {
    const audio = player.current?.querySelector('audio');
    if (!audio) return;
    audio.playbackRate = speed;
    audio.currentTime = 0;
    void audio.play().catch(() => {
      if (audio.isConnected && !audio.error) setError('Lancez l’écoute avec le bouton du lecteur.');
    });
  }

  async function generate() {
    if (active.current) {
      active.current.abort();
      active.current = null;
      setBusy(false);
      return;
    }
    const request = new AbortController();
    active.current = request;
    setError('');
    setBusy(true);
    try {
      const body = draft ? { gender, seq: draft.seq, revision: draft.revision, fr: draft.fr } : { rule, gender };
      const res = await fetch(draft?.url ?? '/api/admin/voice-preview', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        credentials: 'same-origin',
        body: JSON.stringify(body),
        signal: request.signal,
      });
      if (!res.ok) {
        const data = await res.json().catch(() => null);
        if (request.signal.aborted) return;
        const message = data?.error || 'Essai vocal indisponible. Réessayez plus tard.';
        // Un serveur occupé renvoie également 409, sans invalider le texte.
        if (draft && res.status === 409 && data?.stale === true) draft.onStale(message);
        else setError(message);
        return;
      }
      const audio = await res.blob();
      if (request.signal.aborted) return;
      if (audio.type !== 'audio/wav' || audio.size <= 44) {
        setError('Le serveur n’a pas renvoyé un extrait audio lisible.');
        return;
      }
      blobUrl.current = URL.createObjectURL(audio);
      setTiming(draft ? readTiming(res.headers.get('x-basketland-preview')) : null);
      setUrl(blobUrl.current);
    } catch {
      if (!request.signal.aborted) setError('Impossible de joindre le serveur pour l’essai.');
    } finally {
      if (active.current === request) {
        active.current = null;
        setBusy(false);
      }
    }
  }

  return (
    <div ref={player} className="space-y-2">
      {url ? (
        <VoiceAudio
          controls
          preload="metadata"
          src={url}
          aria-labelledby={draft ? undefined : 'dub-sample-text'}
          aria-label={draft ? 'Écouter la correction avant enregistrement' : undefined}
          className="h-10 w-full sm:max-w-sm [color-scheme:dark]"
          onPlay={() => { playback?.element?.pause(); setError(''); }}
          onError={() => {
            URL.revokeObjectURL(url);
            blobUrl.current = null;
            setUrl('');
            setError('Impossible de lire cet essai. Vous pouvez en générer un autre.');
          }}
        />
      ) : (
        <button type="button" className="btn-ghost" onClick={() => void generate()}>
          {busy ? 'Annuler l’essai' : 'Générer l’essai'}
        </button>
      )}
      {url && timing && (
        <div className="space-y-2">
          <p role="status" className={timing.overrun ? 'text-sm text-amber-300' : 'text-sm text-paper'}>
            {timingMessage(timing)}
          </p>
          {timing.tempo > 1 && (
            <div className="flex flex-wrap gap-2 text-sm">
              <button type="button" className="btn-ghost" onClick={() => listenAt(timing.tempo)}>Écouter à ×{decimal(timing.tempo)}</button>
              <button type="button" className="btn-ghost" onClick={() => listenAt(1)}>Écouter à vitesse normale</button>
            </div>
          )}
          <p className="field-hint">
            {timing.track ? 'Prononciations de la VF en cours.' : 'Prononciations des paramètres du serveur.'}
            {' '}La VF finale peut regrouper ou décaler des phrases.
          </p>
        </div>
      )}
      {busy && <p className="field-hint" role="status">Le serveur prépare la voix. Cela peut prendre quelques minutes.</p>}
      {error && <p className="form-error" role="alert">{error}</p>}
    </div>
  );
}
