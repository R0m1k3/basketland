'use client';

import Link from 'next/link';
import { teamInfo } from '@/lib/teams';
import { seasonLabel } from '@/lib/time';
import Hero from '@/components/home/Hero';
import ReplayCard from '@/components/home/ReplayCard';
import CompactGame from '@/components/home/CompactGame';
import GameRow from '@/components/schedule/GameRow';
import { countdown, longDate, nightLabel, playedWhen, relativeDay, shortDate } from '@/components/schedule/dates';
import AutoRefresh from '@/components/ui/AutoRefresh';
import SpoilerToggle from '@/components/ui/SpoilerToggle';
import TeamLogo from '@/components/ui/TeamLogo';
import { IconArrowRight, IconCalendar } from '@/components/ui/Icons';
import ActivityPanel from '@/components/home/ActivityPanel';
import { PageData } from '@/components/page/pageData';
import type { HomePage as HomeData } from '@/components/page/types';

/**
 * Accueil : données de `GET /api/pages/home` (nuit à suivre, replays, jours
 * à venir, classement, activité du serveur, titre de la nuit et ligne « rien
 * en cours » calculés par le serveur) ; libellés de dates et compte à
 * rebours ici.
 */
export default function HomePage() {
  return <PageData<HomeData> url="/api/pages/home">{(d) => <Home d={d} />}</PageData>;
}

function Home({ d }: { d: HomeData }) {
  const { spoilers, today, season, live, replays, night, days, standings } = d;
  const now = new Date();
  const hero = replays[0];
  const nightGames = d.night_games;
  const nextUp = d.next_up_id === null ? undefined : nightGames.find((g) => g.id === d.next_up_id);
  // Traduction automatique (Paramètres) ; où en est la VF des derniers replays.
  const autoTranslate = d.auto_translate;
  const vfCount = d.vf_count;

  return (
    <div data-spoilers={spoilers} className="space-y-12 sm:space-y-16">
      {/* Nouveaux replays, scores et badges sans recharger (toutes les 5 min, onglet visible). */}
      <AutoRefresh />
      {/* Bandeau de date, façon une de journal, puis ce que le serveur traite en ce moment. */}
      <div className="space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3 border-b border-ink-700/70 pb-4">
          <p className="kicker flex flex-wrap items-baseline gap-x-2 gap-y-1">
            <span className="text-paper">{longDate(today)}</span>
            {season !== null && (
              <>
                <span aria-hidden="true" className="text-paper-faint">·</span>
                <span>Saison {seasonLabel(season)}</span>
              </>
            )}
          </p>
          <SpoilerToggle initial={spoilers} />
        </div>
        <ActivityPanel initial={d.activity} idleText={d.idle_text} />
      </div>

      {live.length > 0 && (
        <section aria-labelledby="live-title" className="space-y-4">
          <h2 id="live-title" className="flex items-center gap-3">
            <span className="h-2.5 w-2.5 animate-pulse-live rounded-full bg-live" aria-hidden="true" />
            <span className="section-title">En direct</span>
          </h2>
          <div className="space-y-2.5">
            {live.map((g) => (
              <GameRow key={g.id} game={g} />
            ))}
          </div>
        </section>
      )}

      {/* En large : la colonne « Cette nuit » prend la hauteur du bloc principal
          (son contenu est hors flux) et sa liste défile — une soirée de 15
          matchs ne laisse plus un grand vide sous la une. */}
      <div className="grid gap-6 lg:grid-cols-[minmax(0,1fr)_360px]">
        {hero ? (
          <Hero game={hero} kicker={nightLabel(d.hero_night ?? hero.day_paris)} />
        ) : (
          <section className="panel flex min-h-[320px] flex-col justify-center gap-4 p-8">
            <p className="kicker">Replays</p>
            <h1 className="title-xl">Tous les matchs NBA, en VF</h1>
            <p className="max-w-xl text-paper-dim">
              Les replays apparaissent ici dès qu&apos;ils sont disponibles, avec les sous-titres français synchronisés.
            </p>
            <Link href="/matchs" className="btn-primary w-fit">
              Voir le calendrier
            </Link>
          </section>
        )}

        {/* Cette nuit */}
        <aside aria-labelledby="night-title" className="panel relative overflow-hidden lg:min-h-[440px]">
          <div className="flex flex-col lg:absolute lg:inset-0">
          <div className="shrink-0 border-b border-ink-700/70 px-5 pb-4 pt-5">
            <p className="kicker">{night ? nightLabel(night) : 'Programme'}</p>
            <div className="mt-1 flex items-end justify-between gap-3">
              <h2 id="night-title" className="section-title">
                {night ? d.night_title : 'À venir'}
              </h2>
              {nightGames.length > 0 && (
                <span className="text-sm text-paper-mute">
                  <span className="num text-xl font-semibold text-paper">{nightGames.length}</span> match{nightGames.length > 1 ? 's' : ''}
                </span>
              )}
            </div>
            {nextUp && (
              <p className="mt-2 text-sm text-paper-dim">
                Coup d&apos;envoi <span className="font-medium text-paper">{countdown(nextUp.date_utc, now)}</span>
              </p>
            )}
          </div>
          {nightGames.length === 0 ? (
            <p className="px-5 py-8 text-sm text-paper-mute">Aucun match programmé pour le moment.</p>
          ) : (
            <ol className="scroll-thin flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto p-2">
              {nightGames.map((g) => (
                <li key={g.id}>
                  <CompactGame game={g} highlight={g.id === nextUp?.id} dense />
                </li>
              ))}
            </ol>
          )}
          {nightGames.length > 0 && (
            <Link
              prefetch={false}
              href={`/matchs?d=${nightGames[0].day_paris}`}
              className="mt-auto flex shrink-0 items-center justify-between border-t border-ink-700/70 px-5 py-3.5 text-sm font-medium text-paper-dim transition-colors hover:bg-ink-800 hover:text-paper focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-flame"
            >
              <span className="flex items-center gap-2">
                <IconCalendar />
                Voir dans le calendrier
              </span>
              <IconArrowRight />
            </Link>
          )}
          </div>
        </aside>
      </div>

      {/* Replays disponibles */}
      {replays.length > 1 && (
        <section id="replays" aria-labelledby="replays-title" className="scroll-mt-24 space-y-5">
          <div className="flex items-end justify-between gap-4">
            <div>
              <p className="kicker">Avec sous-titres français</p>
              <h2 id="replays-title" className="section-title mt-1">
                Replays disponibles
              </h2>
              <VfSummary {...vfCount} auto={autoTranslate} night={d.night_window_label} />
            </div>
            <Link href="/matchs" className="link-more">
              Calendrier
              <IconArrowRight />
            </Link>
          </div>
          <div className="scroll-row -mx-4 flex snap-x snap-mandatory gap-3 overflow-x-auto px-4 pb-2 sm:grid sm:grid-cols-2 sm:overflow-visible sm:pb-0 lg:mx-0 lg:grid-cols-4 lg:px-0">
            {replays.slice(1, 9).map((g) => (
              <ReplayCard key={g.id} game={g} when={playedWhen(g.day_paris, g.time_paris, today)} className="w-[82%] shrink-0 snap-start sm:w-auto" />
            ))}
          </div>
        </section>
      )}

      {/* Prochains jours */}
      {days.length > 0 && (
        <section aria-labelledby="next-title" className="space-y-5">
          <div className="flex items-end justify-between gap-4">
            <div>
              <p className="kicker">Les prochains jours</p>
              <h2 id="next-title" className="section-title mt-1">
                À venir
              </h2>
            </div>
            <Link href={`/matchs?d=${days[0].key}`} className="link-more">
              Tout le calendrier
              <IconArrowRight />
            </Link>
          </div>
          <div className="scroll-row -mx-4 flex snap-x snap-mandatory gap-3 overflow-x-auto px-4 pb-2 md:mx-0 md:grid md:grid-cols-2 md:overflow-visible md:px-0 md:pb-0 xl:grid-cols-4">
            {days.map((d) => (
              <div key={d.key} className="panel-soft flex w-[85%] shrink-0 snap-start flex-col md:w-auto">
                <div className="flex items-baseline justify-between gap-2 border-b border-ink-700/60 px-4 py-3">
                  <h3 className="font-display text-xl font-semibold uppercase tracking-wide">{relativeDay(d.key, today)}</h3>
                  <span className="text-xs text-paper-mute">
                    {['Demain', "Aujourd'hui"].includes(relativeDay(d.key, today)) ? `${shortDate(d.key)} · ` : ''}
                    {d.games.length} match{d.games.length > 1 ? 's' : ''}
                  </span>
                </div>
                <ol className="flex flex-col gap-0.5 p-1.5">
                  {d.games.slice(0, 6).map((g) => (
                    <li key={g.id}>
                      <CompactGame game={g} />
                    </li>
                  ))}
                </ol>
                <Link
                  prefetch={false}
                  href={`/matchs?d=${d.key}`}
                  className="mt-auto flex items-center gap-1.5 px-4 pb-4 pt-1 text-sm font-medium text-paper-mute transition-colors hover:text-paper focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-flame"
                >
                  {d.games.length > 7
                    ? `${d.games.length - 6} autres matchs`
                    : d.games.length === 7
                      ? '1 autre match'
                      : 'Voir la journée'}
                  <IconArrowRight />
                </Link>
              </div>
            ))}
          </div>
        </section>
      )}

      {/* Classement en bref */}
      {standings && standings.length > 0 && (
        <section aria-labelledby="std-title" className="space-y-5">
          <div className="flex items-end justify-between gap-4">
            <div>
              <p className="kicker">Têtes de série</p>
              <h2 id="std-title" className="section-title mt-1">
                Le classement
              </h2>
            </div>
            <Link href="/classement" className="link-more">
              Classement complet
              <IconArrowRight />
            </Link>
          </div>
          <div className="grid gap-4 md:grid-cols-2">
            {standings.map((conf) => (
              <div key={conf.conference} className="panel-soft p-2">
                <h3 className="kicker px-3 pb-2 pt-2">
                  {conf.conference}
                </h3>
                <ol>
                  {conf.rows.slice(0, 5).map((r, i) => {
                    const t = teamInfo(r.abbr);
                    return (
                      <li key={r.abbr}>
                        <Link
                          prefetch={false}
                          href={`/equipes/${r.abbr}`}
                          className="flex items-center gap-3 rounded-lg px-3 py-2 transition-colors hover:bg-ink-800 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-flame"
                        >
                          <span className="num w-5 text-lg font-medium text-paper-faint">{r.seed || i + 1}</span>
                          <TeamLogo abbr={r.abbr} size={28} />
                          <span className="min-w-0 flex-1 truncate font-display text-base font-semibold uppercase tracking-wide">{t.nick}</span>
                          <span className="num text-lg font-semibold">
                            {r.wins}–{r.losses}
                          </span>
                        </Link>
                      </li>
                    );
                  })}
                </ol>
              </div>
            ))}
          </div>
        </section>
      )}
    </div>
  );
}

/**
 * Où en est la VF des derniers replays : prêts, en cours, en partie traduits,
 * pas encore commencés (traduits dès que possible, la nuit, ou à la demande
 * quand la traduction automatique est désactivée).
 */
function VfSummary({
  ready,
  running,
  partial,
  todo,
  auto,
  night,
}: {
  ready: number;
  running: number;
  partial: number;
  todo: number;
  auto: boolean;
  /** `nightWindowLabel()`, lu par le serveur. */
  night: string | null;
}) {
  const item = (n: number, label: string, dot: string) =>
    n > 0 && (
      <span className="inline-flex items-center gap-1.5">
        <span className={`h-1.5 w-1.5 rounded-full ${dot}`} aria-hidden="true" />
        <span className="num font-medium text-paper">{n}</span> {label}
      </span>
    );
  return (
    <p className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-paper-mute" aria-label="État de la traduction des commentaires">
      {item(ready, 'en VF', 'bg-win')}
      {item(running, 'en cours', 'bg-flame')}
      {item(partial, 'en partie traduit' + (partial > 1 ? 's' : ''), 'bg-flame/50')}
      {item(todo, 'à traduire', 'bg-ink-500')}
      <span className="text-paper-faint">
        {!auto
          ? 'Traduction à la demande : « Sous-titrer ce match » sur la fiche'
          : night === 'en continu'
            ? 'Traduits dès que le replay est disponible, en pause pendant la lecture'
            : `${night ? `Traduction automatique ${night}, ` : ''}un match ouvert est traduit aussitôt`}
      </span>
    </p>
  );
}
