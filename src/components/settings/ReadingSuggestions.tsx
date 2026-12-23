'use client';

import { useState } from 'react';
import { suggestions, withSuggestions } from './nbaReadings';
import VoiceAudio from './VoiceAudio';

export default function ReadingSuggestions({ list, busy, onAdd }: {
  list: string;
  busy: boolean;
  onAdd: (text: string, added: number) => void;
}) {
  const [open, setOpen] = useState(false);
  const [index, setIndex] = useState(0);
  const [gender, setGender] = useState('male');
  const [failed, setFailed] = useState('');
  const current = suggestions[index];
  const file = `/prononciations/${current.clip}-${gender}.mp3`;
  const one = withSuggestions(list, [current]);
  const all = withSuggestions(list);
  return (
    <div>
      <button
        type="button"
        className="btn-ghost"
        aria-expanded={open}
        aria-controls="dub-suggestions"
        onClick={() => setOpen(v => !v)}
      >{open ? 'Masquer les suggestions NBA' : 'Écouter les suggestions NBA'}</button>
      <div id="dub-suggestions" hidden={!open}>
        {open && (
          <section aria-label="Suggestions NBA" className="panel-soft mt-3 space-y-3 p-4">
            <div className="flex flex-wrap gap-3">
              <label className="min-w-0 flex-1 basis-44">
                <span className="field-label">Nom du joueur</span>
                <select className="field" value={index} onChange={event => setIndex(Number(event.target.value))}>
                  {suggestions.map((s, i) => <option key={s.clip} value={i}>{s.name}</option>)}
                </select>
              </label>
              <label className="min-w-0 flex-1 basis-40">
                <span className="field-label">Voix de la comparaison</span>
                <select className="field" value={gender} onChange={event => setGender(event.target.value)}>
                  <option value="male">Masculine</option>
                  <option value="female">Féminine</option>
                </select>
              </label>
            </div>
            <p id="dub-compare-text" className="break-words text-sm text-paper-dim">
              Écoutez la lecture initiale, puis « <strong className="text-paper">{current.reading}</strong> ».
            </p>
            <VoiceAudio
              key={file}
              controls
              preload="none"
              src={file}
              aria-labelledby="dub-compare-text"
              className="h-10 w-full [color-scheme:dark]"
              onError={() => setFailed(file)}
              onPlaying={() => setFailed('')}
            />
            {failed === file && <p role="alert" className="form-error">Impossible de lire la comparaison.</p>}
            <div className="flex flex-wrap gap-2">
              <button type="button" className="btn-ghost" disabled={busy || !one.added}
                onClick={() => onAdd(one.text, one.added)}>
                {one.added || one.tooLong ? 'Ajouter ce nom' : 'Nom déjà dans la liste'}
              </button>
              {all.added > one.added && (
                <button type="button" className="btn-ghost" disabled={busy}
                  onClick={() => onAdd(all.text, all.added)}>
                  {all.added === 1 ? 'Ajouter le nom restant' : `Ajouter les ${all.added} noms absents`}
                </button>
              )}
            </div>
            <p className="field-hint">
              {all.tooLong
                ? (one.tooLong ? 'La liste est limitée à 2 000 caractères.' : 'La liste manque de place pour ajouter toutes les suggestions.')
                : 'Les extraits du duo sont prêts à écouter. Vos lignes restent intactes. Enregistrez pour appliquer vos choix.'}
            </p>
          </section>
        )}
      </div>
    </div>
  );
}
