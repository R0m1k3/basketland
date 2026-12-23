'use client';

import { useState } from 'react';
import Link from 'next/link';
import { postJson } from '@/components/auth/client';
import type { DubRun, TranslateRun, TranslateTuningView } from '@/components/page/types';

type Msg = { ok: boolean; text: string } | null;
type Reply = { translateTuning: TranslateTuningView };

const PARALLEL: { value: number; hint: string }[] = [
  { value: 1, hint: 'petite carte' },
  { value: 2, hint: 'par défaut' },
  { value: 3, hint: '' },
  { value: 4, hint: 'le plus rapide' },
];

const PROMPTS: { value: TranslateTuningView['prompt']; label: string; hint: string }[] = [
  { value: 'complet', label: 'Complet', hint: 'glossaire entier, contexte 8192' },
  { value: 'court', label: 'Court', hint: 'trois fois moins de texte, contexte 4096' },
];

const radio = (checked: boolean) =>
  `flex h-full flex-col items-center justify-center rounded-xl border px-2 py-3 text-center transition peer-focus-visible:ring-2 peer-focus-visible:ring-flame/60 ${
    checked ? 'border-flame/70 bg-flame/10' : 'border-ink-600 bg-ink-850 hover:border-ink-500'
  }`;

function retries(r: TranslateRun): number {
  const s = r.stats;
  return (s.mtRetries ?? 0) + s.wholeRetries + s.targetedRetries + s.splits + s.plain + s.repairs;
}

function speed(value: number | null): string {
  return value == null ? '—' : `${value.toLocaleString('fr-FR')} ×`;
}

function day(iso: string): string {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? '' : d.toLocaleDateString('fr-FR', { day: 'numeric', month: 'short' });
}

/**
 * « Vitesse de traduction » (administrateurs) : trois réglages de la
 * traduction locale, enregistrés aussitôt (POST /api/admin/settings
 * { translateParallel | translatePrompt | translateCompact }) et appliqués au
 * prochain match traduit, puis le bilan des derniers matchs traduits pour
 * juger de leur effet.
 */
export default function TranslateSpeedSettings({ initial, runs, dubRuns = [] }: { initial: TranslateTuningView; runs: TranslateRun[]; dubRuns?: DubRun[] }) {
  const [t, setT] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<Msg>(null);

  async function save(body: Record<string, unknown>, next: TranslateTuningView) {
    if (busy) return;
    const prev = t;
    setBusy(true);
    setMsg(null);
    setT(next); // affichage immédiat, annulé si le serveur refuse
    const r = await postJson<Reply>('/api/admin/settings', body);
    setBusy(false);
    if (!r.ok) {
      setT(prev);
      return setMsg({ ok: false, text: r.error });
    }
    setT(r.data.translateTuning);
    setMsg({ ok: true, text: 'Enregistré : appliqué au prochain match traduit.' });
  }

  return (
    <div className="panel overflow-hidden">
      <fieldset className="space-y-6 p-5 sm:p-6" disabled={busy}>
        <legend className="sr-only">Vitesse de traduction</legend>
        <div>
          <p className="font-display text-lg font-bold uppercase tracking-wide text-paper" aria-hidden="true">
            Vitesse de traduction
          </p>
          <p className="mt-0.5 text-sm text-paper-mute">
            Réglages de la traduction locale (Ollama). Changez-en un à la fois, traduisez un match, puis comparez les bilans
            ci-dessous.
          </p>
        </div>

        <div className="space-y-2">
          <p id="ts-parallel" className="text-sm font-semibold text-paper">
            Lots traduits en même temps
          </p>
          <div className="grid grid-cols-4 gap-2" role="radiogroup" aria-labelledby="ts-parallel">
            {PARALLEL.map((o) => {
              const checked = t.parallel === o.value;
              return (
                <label key={o.value} className="relative block cursor-pointer">
                  <input
                    type="radio"
                    name="translate-parallel"
                    value={o.value}
                    checked={checked}
                    onChange={() => void save({ translateParallel: o.value }, { ...t, parallel: o.value })}
                    className="peer sr-only"
                  />
                  <span className={radio(checked)}>
                    <span className={`text-lg font-semibold tabular-nums ${checked ? 'text-flame-hot' : 'text-paper'}`}>{o.value}</span>
                    <span className="text-xs text-paper-faint">{o.hint || ' '}</span>
                  </span>
                </label>
              );
            })}
          </div>
          {!PARALLEL.some((o) => o.value === t.parallel) && <p className="text-sm text-paper-dim">Réglage actuel : {t.parallel} lots.</p>}
          <p className="text-xs leading-relaxed text-paper-faint">
            Chaque requête simultanée réserve de la mémoire sur la carte graphique. Si le modèle déborde dans la RAM,
            réduisez le nombre de requêtes.
          </p>
        </div>

        <div className="space-y-2">
          <p id="ts-prompt" className="text-sm font-semibold text-paper">
            Consignes données au modèle
          </p>
          <div className="grid grid-cols-2 gap-2" role="radiogroup" aria-labelledby="ts-prompt">
            {PROMPTS.map((o) => {
              const checked = t.prompt === o.value;
              return (
                <label key={o.value} className="relative block cursor-pointer">
                  <input
                    type="radio"
                    name="translate-prompt"
                    value={o.value}
                    checked={checked}
                    onChange={() => void save({ translatePrompt: o.value }, { ...t, prompt: o.value })}
                    className="peer sr-only"
                  />
                  <span className={radio(checked)}>
                    <span className={`font-semibold ${checked ? 'text-flame-hot' : 'text-paper'}`}>{o.label}</span>
                    <span className="text-xs text-paper-faint">{o.hint}</span>
                  </span>
                </label>
              );
            })}
          </div>
          <p className="text-xs leading-relaxed text-paper-faint">
            Le choix des consignes et le format compact concernent les modèles de dialogue. Hy-MT3 utilise ses propres
            consignes et traduit une phrase à la fois.
          </p>
        </div>

        <div className="flex items-center gap-4">
          <div className="min-w-0 flex-1">
            <p id="ts-compact" className="text-sm font-semibold text-paper">
              Réponse compacte et verrouillée
            </p>
            <p className="mt-0.5 text-xs leading-relaxed text-paper-faint">
              Ce format limite les oublis et les décalages entre les lignes. Si Ollama le refuse, la traduction continue
              avec le format habituel.
            </p>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={t.compact}
            aria-labelledby="ts-compact"
            onClick={() => void save({ translateCompact: !t.compact }, { ...t, compact: !t.compact })}
            className={`relative inline-flex h-7 w-12 shrink-0 items-center rounded-full border transition focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-flame/60 disabled:cursor-wait disabled:opacity-70 ${
              t.compact ? 'border-flame bg-flame' : 'border-ink-500 bg-ink-800'
            }`}
          >
            <span
              className={`inline-block h-5 w-5 rounded-full shadow-[0_1px_3px_rgba(0,0,0,.5)] transition-transform ${
                t.compact ? 'translate-x-[22px] bg-ink-950' : 'translate-x-[3px] bg-paper-dim'
              }`}
              aria-hidden="true"
            />
          </button>
        </div>

        {msg && (
          <p className={msg.ok ? 'form-ok' : 'form-error'} role={msg.ok ? 'status' : 'alert'}>
            {msg.text}
          </p>
        )}
      </fieldset>

      <div className="border-t border-ink-700/70 p-5 sm:p-6">
        <p className="text-sm font-semibold text-paper">Derniers matchs traduits</p>
        {runs.length === 0 ? (
          <p className="mt-2 text-sm text-paper-mute">
            Aucun bilan pour l’instant : le premier apparaît ici dès qu’un match aura été traduit avec cette version.
          </p>
        ) : (
          <ul className="mt-3 divide-y divide-ink-700/60 border-y border-ink-700/60">
            {runs.map((r) => {
              const overflow = !!r.gpu && r.gpu.includes('déborde');
              return (
                <li key={r.matchId ?? r.at} className="grid gap-x-6 gap-y-2 py-3 sm:grid-cols-[minmax(0,1fr)_auto]">
                  <div className="min-w-0">
                    {r.matchId !== null ? (
                      <Link
                        href={`/matchs/${r.matchId}`}
                        className="text-sm text-paper underline decoration-ink-500 underline-offset-2 hover:decoration-flame"
                      >
                        {r.label ?? `Match ${r.matchId}`}
                      </Link>
                    ) : (
                      <span className="text-sm text-paper">{r.label ?? '—'}</span>
                    )}
                    <p className="mt-0.5 text-xs text-paper-faint">
                      {day(r.at)} · {r.chunks} tronçon{r.chunks > 1 ? 's' : ''} sur {r.chunksTotal}
                      {r.finished ? '' : ' · interrompu'} · {r.translateModel}, {r.parallel} lot{r.parallel > 1 ? 's' : ''}, prompt{' '}
                      {r.prompt}
                      {r.compact ? ', réponse compacte' : ''}
                    </p>
                    {overflow && <p className="mt-0.5 text-xs text-loss">Le modèle déborde dans la RAM : traduction ralentie.</p>}
                  </div>
                  <dl className="grid grid-cols-3 gap-4 text-xs sm:text-right">
                    <div>
                      <dt className="text-paper-faint" title="Minutes de vidéo traduites par minute de calcul">
                        Vitesse
                      </dt>
                      <dd className="text-base font-semibold tabular-nums text-paper">{speed(r.speed)}</dd>
                    </div>
                    <div>
                      <dt className="text-paper-faint" title="Jetons écrits par seconde par le modèle (Ollama embarqué)">
                        Débit
                      </dt>
                      <dd className="text-base tabular-nums text-paper-dim">
                        {r.stats.tokensPerSec ? `${Math.round(r.stats.tokensPerSec)}` : '—'}
                        {r.stats.tokensPerSec ? <span className="text-xs text-paper-faint"> jetons/s</span> : null}
                      </dd>
                    </div>
                    <div>
                      <dt className="text-paper-faint" title="Lots ou lignes redemandés au modèle, sur le total des requêtes">
                        Reprises
                      </dt>
                      <dd className="text-base tabular-nums text-paper-dim">
                        {retries(r)}
                        <span className="text-xs text-paper-faint"> / {r.stats.requests}</span>
                      </dd>
                      {r.stats.failed > 0 && <dd className="text-loss">{r.stats.failed} en échec</dd>}
                    </div>
                  </dl>
                </li>
              );
            })}
          </ul>
        )}
        <p className="mt-3 text-xs leading-relaxed text-paper-faint">
          À 2 ×, une heure de match est traduite en trente minutes. Les reprises incluent les traductions redemandées
          après vérification des noms, des statistiques et du vocabulaire.
        </p>
      </div>

      <div className="border-t border-ink-700/70 p-5 sm:p-6">
        <p className="text-sm font-semibold text-paper">Derniers matchs doublés (VF doublée)</p>
        {dubRuns.length === 0 ? (
          <p className="mt-2 text-sm text-paper-mute">Aucun bilan pour l’instant : le premier apparaît ici dès qu’un match aura été doublé.</p>
        ) : (
          <ul className="mt-3 divide-y divide-ink-700/60 border-y border-ink-700/60">
            {dubRuns.map((r) => (
              <li key={r.matchId ?? r.at} className="grid gap-x-6 gap-y-2 py-3 sm:grid-cols-[minmax(0,1fr)_auto]">
                <div className="min-w-0">
                  {r.matchId !== null ? (
                    <Link
                      href={`/matchs/${r.matchId}`}
                      className="text-sm text-paper underline decoration-ink-500 underline-offset-2 hover:decoration-flame"
                    >
                      {r.label ?? `Match ${r.matchId}`}
                    </Link>
                  ) : (
                    <span className="text-sm text-paper">{r.label ?? '—'}</span>
                  )}
                  <p className="mt-0.5 text-xs text-paper-faint">
                    {day(r.at)} · {r.chunks} tronçon{r.chunks > 1 ? 's' : ''} sur {r.chunksTotal}
                    {r.finished ? '' : ' · interrompu'} · {r.lines} répliques · {r.voicesCloned} voix clonée
                    {r.voicesCloned > 1 ? 's' : ''}, {r.voicesPreset} prédéfinie{r.voicesPreset > 1 ? 's' : ''}
                    {r.retakes ? ` · ${r.retakes} ${r.retakes > 1 ? 'reprises vocales retenues' : 'reprise vocale retenue'}` : ''}
                    {r.device ? ` · ${r.device}` : ''}
                  </p>
                  {r.linesByVoice && Object.keys(r.linesByVoice).length > 0 && (
                    <p className="mt-1 text-xs tabular-nums text-paper">
                      {Object.entries(r.linesByVoice).map(([id, n]) =>
                        `Voix ${Number(id) + 1} · ${n} réplique${n > 1 ? 's' : ''}`
                      ).join(' / ')}
                      {Object.values(r.linesByVoice).reduce((sum, n) => sum + n, 0) < r.lines &&
                        ' (répartition partielle)'}
                    </p>
                  )}
                </div>
                <dl className="grid grid-cols-3 gap-4 text-xs sm:text-right">
                  <div>
                    <dt className="text-paper-faint" title="Secondes de voix produites par seconde de calcul">
                      Vitesse
                    </dt>
                    <dd className="text-base font-semibold tabular-nums text-paper">{speed(r.speed)}</dd>
                  </div>
                  <div>
                    <dt className="text-paper-faint" title="Répliques accélérées pour tenir dans leur place">
                      Accélérées
                    </dt>
                    <dd className="text-base tabular-nums text-paper-dim">{r.accelerated}</dd>
                  </div>
                  <div>
                    <dt className="text-paper-faint" title="Répliques décalées après leur place prévue">
                      Décalées
                    </dt>
                    <dd className="text-base tabular-nums text-paper-dim">{r.shifted}</dd>
                    {r.failed > 0 && <dd className="text-loss">{r.failed} en échec</dd>}
                  </div>
                </dl>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
