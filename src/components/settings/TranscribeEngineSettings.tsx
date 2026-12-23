'use client';

import { useState } from 'react';
import { postJson } from '@/components/auth/client';
import type { TranscribeEngine } from '@/components/page/types';

type Msg = { ok: boolean; text: string } | null;

const OPTIONS: { value: TranscribeEngine; title: string; text: string }[] = [
  {
    value: 'parakeet',
    title: 'Parakeet v3',
    text: 'Le plus rapide sur un son clair. BasketLand corrige les noms après l’écoute. Si Parakeet ne se charge pas, Whisper turbo prend le relais.',
  },
  {
    value: 'whisper',
    title: 'Whisper turbo',
    text: 'À essayer si la salle est bruyante ou si des noms sont mal reconnus. Whisper reçoit l’effectif du match pendant l’écoute. Il demande plus de temps que Parakeet.',
  },
  {
    value: 'whisper-large',
    title: 'Whisper large-v3',
    text: 'Une autre écoute si turbo se trompe encore. Ce modèle utilise aussi l’effectif et demande environ deux à trois fois plus de temps que turbo.',
  },
];

/**
 * « Transcription des commentateurs » (administrateurs) : moteur embarqué qui
 * transcrit l'audio anglais avant la traduction, enregistré aussitôt
 * (POST /api/admin/settings { transcribeEngine }). Vaut pour les prochaines
 * traductions ; une piste déjà faite garde son moteur (« Relancer la
 * traduction » la refait).
 */
export default function TranscribeEngineSettings({
  initial,
  override = null,
}: {
  initial: TranscribeEngine;
  /** Raison pour laquelle le choix est ignoré par le serveur (variable d'environnement…). */
  override?: string | null;
}) {
  const [engine, setEngine] = useState<TranscribeEngine>(initial);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<Msg>(null);
  const [overrideMsg, setOverrideMsg] = useState<string | null>(override);

  async function choose(next: TranscribeEngine) {
    if (next === engine || busy) return;
    const prev = engine;
    setBusy(true);
    setMsg(null);
    setEngine(next); // affichage immédiat, annulé si le serveur refuse
    const r = await postJson<{ transcribeEngine: TranscribeEngine; transcribeEngineOverride?: string | null }>('/api/admin/settings', { transcribeEngine: next });
    setBusy(false);
    if (!r.ok) {
      setEngine(prev);
      return setMsg({ ok: false, text: r.error });
    }
    setEngine(r.data.transcribeEngine);
    setOverrideMsg(r.data.transcribeEngineOverride ?? null);
    setMsg({
      ok: true,
      text:
        r.data.transcribeEngine === 'whisper-large'
          ? 'Whisper large-v3 choisi pour les prochaines traductions. Le modèle (~3 Go) est téléchargé au début de la première transcription.'
          : r.data.transcribeEngine === 'parakeet'
            ? 'Parakeet choisi pour les prochaines traductions. Au premier usage, le téléchargement peut atteindre 2,5 Go selon le matériel.'
            : 'Whisper turbo choisi pour les prochaines traductions. Le modèle pèse environ 1,6 Go.',
    });
  }

  return (
    <div className="panel overflow-hidden">
      <fieldset className="space-y-4 p-5 sm:p-6" disabled={busy}>
        <legend className="sr-only">Transcription des commentateurs</legend>
        <div>
          <p className="font-display text-lg font-bold uppercase tracking-wide text-paper" aria-hidden="true">
            Transcription des commentateurs
          </p>
          <p className="mt-0.5 text-sm text-paper-mute">Le moteur qui écoute les commentaires anglais avant leur traduction.</p>
        </div>

        <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
          {OPTIONS.map((o) => {
            const checked = engine === o.value;
            return (
              <label key={o.value} className="relative block cursor-pointer">
                <input
                  type="radio"
                  name="transcribe-engine"
                  value={o.value}
                  checked={checked}
                  onChange={() => void choose(o.value)}
                  className="peer sr-only"
                />
                <span
                  className={`flex h-full gap-3 rounded-xl border p-4 transition peer-focus-visible:ring-2 peer-focus-visible:ring-flame/60 ${
                    checked ? 'border-flame/70 bg-flame/10' : 'border-ink-600 bg-ink-850 hover:border-ink-500'
                  }`}
                >
                  <span className="min-w-0 flex-1">
                    <span className="flex items-center gap-2">
                      <span className={`font-semibold ${checked ? 'text-flame-hot' : 'text-paper'}`}>{o.title}</span>
                      {o.value === 'parakeet' && <span className="text-xs text-paper-mute">(par défaut)</span>}
                    </span>
                    <span className="mt-1 block text-sm leading-relaxed text-paper-dim">{o.text}</span>
                  </span>
                  <span
                    className={`mt-1 flex h-4 w-4 shrink-0 items-center justify-center rounded-full border ${checked ? 'border-flame' : 'border-ink-500'}`}
                    aria-hidden="true"
                  >
                    {checked && <span className="h-2 w-2 rounded-full bg-flame" />}
                  </span>
                </span>
              </label>
            );
          })}
        </div>

        {overrideMsg && (
          <p className="form-error" role="alert">
            {overrideMsg}
          </p>
        )}

        <p className="border-t border-ink-700/60 pt-4 text-xs leading-relaxed text-paper-mute">
          Pour appliquer ce choix à un match déjà traduit, choisissez « Relancer la traduction » sur sa fiche.
          Ce réglage concerne la transcription locale. Un serveur externe (TRANSCRIBE_URL) utilise son propre moteur.
        </p>

        {msg && (
          <p className={msg.ok ? 'form-ok' : 'form-error'} role={msg.ok ? 'status' : 'alert'}>
            {msg.text}
          </p>
        )}
      </fieldset>
    </div>
  );
}
