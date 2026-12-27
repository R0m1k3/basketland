'use client';

import { useState, type FormEvent } from 'react';
import { postJson } from '@/components/auth/client';
import type { DubVoiceMode } from '@/components/page/types';
import ReadingSuggestions from './ReadingSuggestions';
import VoiceAudio from './VoiceAudio';
import VoiceSample from './VoiceSample';

const voices: { mode: DubVoiceMode; label: string; description: string }[] = [
  {
    mode: 'original',
    label: 'Commentateurs du match',
    description: 'Reprend les timbres d’origine avec l’accord des commentateurs. Si les extraits d’un locuteur sont inutilisables, BasketLand réutilise une voix clonée du même match. Sans clone, la VO et les sous-titres restent disponibles.',
  },
  {
    mode: 'duo',
    label: 'Duo français',
    description: 'Attribue une voix féminine ou masculine à chaque commentateur identifié. Conseillé pour une diction régulière ou quand la foule couvre les voix. Aucun extrait vocal à prélever.',
  },
  {
    mode: 'minimax',
    label: 'Voix MiniMax',
    description: 'Voix plus vives, fabriquées en ligne : le texte français des répliques est envoyé à MiniMax. Quand le quota de votre forfait est épuisé, le doublage attend puis reprend seul.',
  },
];

const demos = {
  duo: { src: '/duo-francais.mp3', title: 'Écouter le duo français · 6 s' },
  minimax: { src: '/voix-minimax.mp3', title: 'Écouter les voix MiniMax · 7 s' },
};

function PronunciationPreview({ list }: { list: string }) {
  const [index, setIndex] = useState(0);
  const [voice, setVoice] = useState('male');
  const rules = list.split('\n').map(s => s.trim()).filter(s => /^[^=]+=\s*\S/.test(s));
  if (!rules.length) return null;
  const current = Math.min(index, rules.length - 1);
  const rule = rules[current];
  return (
    <section aria-label="Essai de prononciation" className="panel-soft space-y-3 p-4">
      <p className="text-sm font-semibold text-paper">Essayer avant d’enregistrer</p>
      <div className="flex flex-wrap gap-3">
        {rules.length > 1 && (
          <label className="min-w-0 flex-1 basis-44">
            <span className="field-label">Nom à écouter</span>
            <select className="field" value={current} onChange={event => setIndex(Number(event.target.value))}>
              {rules.map((s, i) => <option key={i} value={i}>{s}</option>)}
            </select>
          </label>
        )}
        <label className="min-w-0 flex-1 basis-44">
          <span className="field-label">Voix de l’essai</span>
          <select className="field" value={voice} onChange={event => setVoice(event.target.value)}>
            <option value="male">Masculine</option>
            <option value="female">Féminine</option>
          </select>
        </label>
      </div>
      <p id="dub-sample-text" className="break-words text-sm text-paper-dim">« Le ballon est pour {rule.split('=')[0].trim()}. »</p>
      <VoiceSample key={voice + rule} rule={rule} gender={voice} />
      <p className="field-hint">Au premier essai, le serveur peut télécharger le modèle vocal (environ 1,1 Go). L’essai utilise le processeur et laisse les pistes intactes.</p>
    </section>
  );
}

function Pronunciations({ initial }: { initial: string }) {
  const [saved, setSaved] = useState(initial);
  const [list, setList] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string }>();

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setMessage(undefined);
    const result = await postJson<{ dubPronunciations: string }>('/api/admin/settings', { dubPronunciations: list });
    setBusy(false);
    if (!result.ok || result.data.dubPronunciations !== list.trim()) {
      setMessage({ ok: false, text: result.ok ? 'Le serveur n’a pas enregistré les prononciations.' : result.error });
      return;
    }
    setSaved(result.data.dubPronunciations);
    setList(result.data.dubPronunciations);
    setMessage({ ok: true, text: 'Prononciations enregistrées pour les prochains doublages.' });
  }

  return (
    <details className="border-t border-ink-700/60 pt-4" onToggle={event => {
      if (!event.currentTarget.open) event.currentTarget.querySelectorAll('audio').forEach(audio => audio.pause());
    }}>
      <summary className="cursor-pointer text-sm font-semibold text-paper">Prononciation des noms</summary>
      <form className="mt-3 space-y-3" onSubmit={submit} aria-busy={busy}>
        <p id="dub-readings-hint" className="text-sm leading-relaxed text-paper-mute">
          Recopiez le nom tel qu’il apparaît dans les sous-titres, puis écrivez sa prononciation
          après le signe =. Par exemple, <span className="whitespace-nowrap text-paper-dim">Wemby = Ouèm-bi</span>.
          Les sous-titres gardent leur orthographe.
        </p>
        <ReadingSuggestions list={list} busy={busy} onAdd={(text, added) => {
          setList(text);
          setMessage({ ok: true, text: added === 1
            ? 'Une suggestion ajoutée. Pensez à enregistrer.'
            : `${added} suggestions ajoutées. Pensez à enregistrer.` });
        }} />
        <div>
          <label htmlFor="dub-readings" className="field-label">Une prononciation par ligne</label>
          <textarea
            id="dub-readings"
            className="field min-h-[6rem] font-mono text-sm"
            aria-describedby="dub-readings-hint"
            maxLength={2000}
            placeholder="Wemby = Ouèm-bi"
            value={list}
            disabled={busy}
            onChange={(event) => {
              setList(event.target.value);
              setMessage(undefined);
            }}
            spellCheck={false}
          />
        </div>
        <PronunciationPreview list={list} />
        {message && (
          <p className={message.ok ? 'form-ok' : 'form-error'} role={message.ok ? 'status' : 'alert'}>
            {message.text}
          </p>
        )}
        <button type="submit" className="btn-primary" disabled={busy || list === saved}>
          {busy ? 'Enregistrement…' : 'Enregistrer les prononciations'}
        </button>
      </form>
    </details>
  );
}

export default function DubVoiceSettings({ initial, pronunciations, minimaxKeySet }: { initial: DubVoiceMode; pronunciations: string; minimaxKeySet: boolean }) {
  const [mode, setMode] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string }>();
  const [audioError, setAudioError] = useState(false);

  const demo = mode === 'minimax' ? demos.minimax : demos.duo;

  async function select(next: DubVoiceMode) {
    if (busy || next === mode) return;
    const previous = mode;
    setMode(next);
    setAudioError(false);
    setBusy(true);
    setMessage(undefined);
    const result = await postJson<{ dubVoiceMode: DubVoiceMode }>('/api/admin/settings', { dubVoiceMode: next });
    setBusy(false);
    if (!result.ok || result.data.dubVoiceMode !== next) {
      setMode(previous);
      setMessage({ ok: false, text: result.ok ? 'Le serveur n’a pas enregistré ce choix.' : result.error });
      return;
    }
    setMessage({ ok: true, text: 'Choix enregistré pour les prochains doublages.' });
  }

  return (
    <div className="panel space-y-4 p-5 sm:p-6" onPlayCapture={event => {
      event.currentTarget.querySelectorAll('audio').forEach(audio => {
        if (audio !== event.target) audio.pause();
      });
    }}>
      <fieldset disabled={busy} aria-busy={busy} className="min-w-0">
        <legend className="font-display text-lg font-bold uppercase tracking-wide text-paper">Voix du doublage</legend>
        <div className="mt-4 grid gap-3 lg:grid-cols-3">
          {voices.map(({ mode: value, label, description }) => (
            <label key={value} className={`flex cursor-pointer items-start gap-3 rounded-xl border p-4 transition focus-within:ring-2 focus-within:ring-flame/60 ${
              mode === value ? 'border-flame/70 bg-flame/10' : 'border-ink-600 bg-ink-850 hover:border-ink-500'
            }`}>
              <input
                type="radio"
                name="dub-voice-mode"
                value={value}
                checked={mode === value}
                onChange={() => void select(value)}
                className="mt-1 h-4 w-4 shrink-0 accent-flame"
              />
              <span>
                <span className={`font-semibold ${mode === value ? 'text-flame-hot' : 'text-paper'}`}>{label}</span>
                <span className="mt-1 block text-sm leading-relaxed text-paper-dim">{description}</span>
              </span>
            </label>
          ))}
        </div>
      </fieldset>
      {mode === 'minimax' && !minimaxKeySet && (
        <p className="form-error" role="alert">Aucune clé MiniMax enregistrée. Ajoutez-la plus bas sur cette page, sinon le doublage ne démarrera pas.</p>
      )}
      {message && (
        <p className={message.ok ? 'form-ok' : 'form-error'} role={message.ok ? 'status' : 'alert'}>
          {message.text}
        </p>
      )}
      <figure className="flex flex-wrap items-center gap-x-6 gap-y-3">
        <figcaption className="min-w-0 flex-1 basis-52">
          <p id="dub-demo" className="text-sm font-semibold text-paper">{demo.title}</p>
          <p className="mt-1 text-xs leading-relaxed text-paper-mute">« Il reste douze secondes. Le ballon ressort… À trois points ! Et ça rentre ! » « Il était tout seul dans le corner. »</p>
        </figcaption>
        <VoiceAudio
          key={demo.src}
          controls
          preload="none"
          src={demo.src}
          aria-labelledby="dub-demo"
          className="h-10 w-full sm:max-w-xs [color-scheme:dark]"
          onError={() => setAudioError(true)}
          onPlaying={() => setAudioError(false)}
        />
        {audioError && <p role="alert" className="form-error">Impossible de lire l’extrait audio.</p>}
      </figure>
      <Pronunciations initial={pronunciations} />
      <p className="border-t border-ink-700/60 pt-4 text-xs leading-relaxed text-paper-mute">
        Les pistes déjà commencées gardent leurs voix et leurs prononciations. Pour les changer, choisissez « Refaire la VF doublée » sur la fiche du match.
      </p>
    </div>
  );
}
