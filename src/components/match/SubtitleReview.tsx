'use client';

import { useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import { apiFetch, ApiError, NETWORK_ERROR } from '@/lib/apiFetch';
import type { PlayPosition } from '@/components/MatchClient';
import VoiceSample from '@/components/settings/VoiceSample';
import { fmtTime } from './format';
import type { Playback } from './playback';
import ReviewPlays from './ReviewPlays';
import { reviewMatches } from './reviewSearch';

interface Line {
  seq: number;
  start: number;
  end: number;
  en: string;
  fr: string | null;
  revision: string;
}

interface Props {
  matchId: number;
  positions: PlayPosition[];
  awayAbbr: string;
  homeAbbr: string;
  playback: Playback;
  dubbing: boolean;
  hasDub: boolean;
  dubReady: boolean;
  onSaved: () => void;
}

// Quand le spectateur met sur pause juste après une phrase, conserver celle
// qu'il a entendue, même si la suivante est déjà très proche.
function atTime(lines: Line[], time: number) {
  const next = lines.findIndex((line) => line.start > time);
  return Math.max(0, (next === -1 ? lines.length : next) - 1);
}

/** Relecture réservée aux administrateurs. Les originaux ne sont chargés
 * qu'à l'ouverture et ne sont jamais ajoutés à la piste du lecteur. */
export default function SubtitleReview({
  matchId, positions, awayAbbr, homeAbbr, playback, dubbing, hasDub, dubReady, onSaved,
}: Props) {
  const url = `/api/matches/${matchId}/subtitles/review`;
  const [lines, setLines] = useState<Line[]>([]);
  const [index, setIndex] = useState(0);
  const [query, setQuery] = useState('');
  const [digitsOnly, setDigitsOnly] = useState(false);
  const [draft, setDraft] = useState('');
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState('');
  const [error, setError] = useState('');
  const [conflict, setConflict] = useState(false);
  const [preview, setPreview] = useState(false);
  const [voice, setVoice] = useState('male');
  const controller = useRef<AbortController | null>(null);
  useEffect(() => () => controller.current?.abort(), []);

  const line = lines[index];
  const visible = useMemo(() => reviewMatches(lines, query, digitsOnly), [lines, query, digitsOnly]);
  // Un replay de deux heures peut contenir plusieurs milliers de phrases.
  // Ne pas reconstruire la liste à chaque frappe dans la correction.
  const options = useMemo(() => lines.map((item, i) => <option key={item.seq} value={i}>
    {fmtTime(item.start)} · {item.fr || `À traduire · ${item.en}`}
  </option>), [lines]);
  const choices = useMemo(() => visible.map((i) => options[i]), [visible, options]);
  const position = visible.indexOf(index);
  const dirty = line && draft.trim() !== (line.fr ?? '');
  const locked = busy || dirty;
  const missing = useMemo(() => lines.filter((item) => item.fr === null).length, [lines]);
  const invalid = /[<>\n\r\u2028\u2029]/.test(draft.trim());
  function choose(i: number, list = lines) {
    setIndex(i);
    setPreview(false);
    setDraft(list[i]?.fr ?? '');
    setError('');
    setConflict(false);
    setNotice('');
  }

  function filter(text: string, digits: boolean) {
    const matches = reviewMatches(lines, text, digits);
    setQuery(text);
    setDigitsOnly(digits);
    choose(matches.includes(index) || !matches.length ? index : matches[0]);
  }

  function showAll(i: number, list = lines) {
    setQuery('');
    setDigitsOnly(false);
    choose(i, list);
  }

  async function load() {
    if (controller.current) return;
    const request = new AbortController();
    controller.current = request;
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const data = await apiFetch<{ lines: Line[] }>(url, { signal: request.signal });
      if (!data.lines?.length) throw new ApiError(409, 'Aucune phrase disponible pour ce replay.');
      setLines(data.lines);
      // Pendant une correction le lecteur peut avoir avancé. En cas de
      // conflit, montrer le dernier texte de cette réplique au même endroit.
      const current = conflict && line
        ? data.lines.findIndex((entry) => entry.seq === line.seq && entry.start === line.start)
        : -1;
      const time = conflict && line ? line.start : playback.currentTime;
      showAll(current < 0 ? atTime(data.lines, time) : current, data.lines);
    } catch (e) {
      if (!request.signal.aborted) setError(e instanceof ApiError ? e.message : NETWORK_ERROR);
    } finally {
      controller.current = null;
      setBusy(false);
    }
  }

  async function save(event: FormEvent) {
    event.preventDefault();
    if (controller.current || !line || position < 0 || !dirty || !draft.trim() || invalid || dubbing || conflict) return;
    const request = new AbortController();
    controller.current = request;
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const data = await apiFetch<{ line: Line }>(url, {
        signal: request.signal,
        json: { seq: line.seq, revision: line.revision, fr: draft.trim() },
      });
      setLines((all) => all.map((item) => item.seq === data.line.seq ? data.line : item));
      setDraft(data.line.fr ?? '');
      setPreview(false);
      // Si la correction a retiré le mot recherché, garder la ligne corrigée à l'écran.
      if (!reviewMatches([data.line], query, digitsOnly).length) {
        setQuery('');
        setDigitsOnly(false);
      }
      setNotice(hasDub
        ? 'Sous-titre corrigé. Relancez le doublage pour actualiser le passage concerné.'
        : 'Sous-titre corrigé. La prochaine VF utilisera cette phrase.');
      onSaved();
    } catch (e) {
      setConflict(e instanceof ApiError && e.status === 409);
      if (!request.signal.aborted) setError(e instanceof ApiError ? e.message : NETWORK_ERROR);
    } finally {
      controller.current = null;
      setBusy(false);
    }
  }

  return (
    <details
      className="panel-soft min-w-0 scroll-mt-24 p-3 sm:p-4"
      onToggle={(event) => {
        if (event.target !== event.currentTarget) return;
        if (!event.currentTarget.open) setPreview(false);
        else if (!lines.length) void load();
      }}
    >
      <summary className="cursor-pointer text-sm font-semibold text-paper">Corriger une phrase</summary>
      {line && (
        <div className="mt-4 space-y-2">
          <label className="block">
            <span className="field-label">Rechercher en français ou en anglais</span>
            <input type="search" className="field w-full" maxLength={100} value={query} disabled={locked}
              placeholder="Nom, expression ou score" onChange={(e) => filter(e.target.value, digitsOnly)} />
          </label>
          <div className="flex flex-wrap items-center gap-x-4 gap-y-2 text-xs">
            <label className="inline-flex items-center gap-2 text-paper">
              <input type="checkbox" checked={digitsOnly} disabled={locked} onChange={(e) => filter(query, e.target.checked)} />
              Avec des chiffres
            </label>
            {(query || digitsOnly) && <>
              <span className="text-paper-dim" aria-live="polite">
                {!visible.length ? 'Aucun résultat' : `${visible.length} résultat${visible.length > 1 ? 's' : ''}`}
              </span>
              <button type="button" className="btn-ghost disabled:opacity-50" disabled={locked} onClick={() => showAll(index)}>Tout afficher</button>
            </>}
          </div>
        </div>
      )}
      {line && position >= 0 && (
        <form className="mt-4 min-w-0 space-y-3" onSubmit={(event) => void save(event)}>
          <label className="block min-w-0">
            <span className="field-label">Sous-titre {index + 1} sur {lines.length}</span>
            <select className="field w-full min-w-0 truncate" disabled={locked} value={index} onChange={(e) => choose(Number(e.target.value))}>
              {choices}
            </select>
          </label>
          <div className="flex flex-wrap gap-2 text-xs">
            {visible.length > 1 && <>
              <button type="button" className="btn-ghost disabled:opacity-50" disabled={locked || position === 0} onClick={() => choose(visible[position - 1])}>Précédent</button>
              <button type="button" className="btn-ghost disabled:opacity-50" disabled={locked || position === visible.length - 1} onClick={() => choose(visible[position + 1])}>Suivant</button>
            </>}
            <button type="button" className="btn-ghost disabled:opacity-50" disabled={locked} onClick={() => showAll(atTime(lines, playback.currentTime))}>À la position du lecteur</button>
            {missing > 0 && <button type="button" className="btn-ghost disabled:opacity-50" disabled={locked} onClick={() => {
              const next = lines.findIndex((item, i) => i > index && item.fr === null);
              showAll(next < 0 ? lines.findIndex((item) => item.fr === null) : next);
            }}>À traduire ({missing})</button>}
          </div>
          <div className="flex flex-wrap items-center gap-2 text-xs">
            {hasDub ? <>
              <span className="w-full text-paper-dim sm:w-auto">Réécouter à {fmtTime(line.start)}</span>
              <button type="button" className="btn px-2.5 text-xs sm:text-sm" onClick={() => playback.replayLine(line.start, false)}>Version originale</button>
              {dubReady && line.fr && <button type="button" className="btn px-2.5 text-xs sm:text-sm" onClick={() => playback.replayLine(line.start, true)}>VF enregistrée</button>}
            </> : <button type="button" className="btn" onClick={() => playback.seek(Math.max(0, line.start - 1.5), true)}>Réécouter à {fmtTime(line.start)}</button>}
          </div>
          <div>
            <p className="field-label">Transcription anglaise</p>
            <p lang="en" className="break-words text-sm text-paper">{line.en}</p>
          </div>
          {positions.length > 0 && (
            <ReviewPlays
              matchId={matchId} positions={positions} awayAbbr={awayAbbr} homeAbbr={homeAbbr}
              start={line.start} end={line.end} playback={playback}
            />
          )}
          <label className="block">
            <span className="field-label">Sous-titre français</span>
            <textarea className="field min-h-[5rem]" rows={2} maxLength={320} value={draft} required disabled={busy}
              placeholder="Cette phrase n’a pas été traduite."
              onChange={(e) => { setDraft(e.target.value); setNotice(''); if (!conflict) setError(''); }} />
          </label>
          <p className="text-xs leading-relaxed text-paper-dim">
            {dubbing ? 'Attendez la fin du doublage avant d’enregistrer.'
              : invalid ? 'Gardez une seule ligne de texte, sans balise.'
              : 'La correction sera visible par tous. Une nouvelle traduction de ce passage peut la remplacer.'}
            {hasDub && !dubbing && !invalid && ' La langue choisie ici ne change que ce lecteur.'}
          </p>
          {dirty && !invalid && !!draft.trim() && !dubbing && !conflict && (
            <div className="space-y-2 text-sm">
              <button type="button" className="btn-ghost" aria-expanded={preview} disabled={busy}
                onClick={() => setPreview(!preview)}>
                {preview ? 'Fermer l’essai vocal' : 'Essayer la correction à voix haute'}
              </button>
              {preview && !busy && (
                <section aria-label="Essai du brouillon" className="space-y-3 rounded-xl bg-black/20 p-3">
                  <label className="block sm:max-w-sm">
                    <span className="field-label">Voix de l’essai</span>
                    <select className="field" value={voice} onChange={(e) => setVoice(e.target.value)}>
                      <option value="male">Duo français · Masculine</option>
                      <option value="female">Duo français · Féminine</option>
                    </select>
                  </label>
                  <p className="field-hint">
                    Écoutez cette ligne seule avant d’enregistrer. L’essai utilise le processeur du serveur et laisse le match intact.
                  </p>
                  <VoiceSample key={voice + draft} gender={voice}
                    draft={{
                      url: `${url}/preview`, playback, seq: line.seq, revision: line.revision, fr: draft.trim(),
                      onStale: (message) => { setError(message); setConflict(true); },
                    }} />
                </section>
              )}
            </div>
          )}
          <div className="flex flex-wrap gap-2 text-sm">
            <button className="btn-primary" type="submit" disabled={busy || dubbing || conflict || !dirty || !draft.trim() || invalid}>Enregistrer la correction</button>
            {dirty && !conflict && <button type="button" className="btn-ghost disabled:opacity-50" disabled={busy} onClick={() => choose(index)}>Annuler la saisie</button>}
          </div>
        </form>
      )}
      {busy && <p className="field-hint mt-2" role="status">{line ? 'Mise à jour…' : 'Chargement des phrases…'}</p>}
      {notice && <p className="mt-2 text-sm text-win" role="status">{notice}</p>}
      {error && <p className="form-error mt-2" role="alert">{error}</p>}
      {(conflict || (error && !line)) && <button className="btn-ghost disabled:opacity-50 mt-2 text-sm" type="button" disabled={busy} onClick={() => void load()}>
        {dirty ? 'Abandonner la saisie et recharger' : 'Recharger les phrases'}
      </button>}
    </details>
  );
}
