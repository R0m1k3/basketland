/**
 * Réponses de `GET /api/pages/…` (serveur Rust, `server/src/pages.rs`) :
 * exactement ce que calculaient les pages serveur. Les `Map` de Node
 * (`dayCounts`, `seasonRecords`) y sont des objets ; `undefined` y est `null`.
 */
import type { Activity, DayCount, GameView, Linescore, MatchDto, MinimaxSettingsView, PublicUser, StandingRow, TeamRecord, TvFr, UserRole } from '@/lib/dto';
import type { TeamInfo } from '@/lib/teams';
import type { SpoilerMode } from '@/components/ui/spoiler-keys';
import type { PlayLite, PlayPosition } from '@/components/MatchClient';

export type Standings = { conference: string; rows: StandingRow[] }[];

/** `GET /api/pages/session?next=` (publique) : layout, `/login`, `/setup`. */
export interface SessionPage {
  has_users: boolean;
  user: { id: number; username: string; role: UserRole } | null;
  next: string;
}

/** `GET /api/pages/home`. */
export interface HomePage {
  spoilers: SpoilerMode;
  today: string;
  season: number | null;
  live: GameView[];
  replays: GameView[];
  hero_night: string | null;
  night: string | null;
  night_title: string | null;
  night_games: GameView[];
  next_up_id: number | null;
  days: { key: string; games: GameView[] }[];
  standings: Standings | null;
  auto_translate: boolean;
  activity: Activity;
  vf_count: { ready: number; running: number; partial: number; todo: number };
  idle_text: string;
  night_window_label: string | null;
}

/** `GET /api/pages/matchs?d=&team=`. */
export interface CalendarPage {
  spoilers: SpoilerMode;
  today: string;
  team: string | null;
  selected: string;
  day: {
    counts: Record<string, DayCount>;
    games: GameView[];
    records: Record<string, TeamRecord>;
    prev: string | null;
    next: string | null;
    replays: number;
    upcoming: number;
    live: number;
    all_night: boolean;
  } | null;
  team_view: { upcoming: GameView[]; played: GameView[]; record: TeamRecord } | null;
}

/** `GET /api/pages/matchs/{id}` (404 : match introuvable). */
export interface MatchPage {
  title: string;
  description: string;
  spoilers: SpoilerMode;
  match: MatchDto;
  linescore: Linescore | null;
  /** Nombre d'actions de jeu ; leur détail : `GET …/actions` (V6). */
  plays_count: number;
  lite: PlayLite[];
  has_video: boolean;
  positions: PlayPosition[];
  auto_translate: boolean;
  is_admin: boolean;
}

/** `GET /api/pages/equipes`. */
export interface TeamsPage {
  season: number | null;
  today: string;
  conferences: {
    conference: TeamInfo['conference'];
    divisions: {
      division: string;
      teams: { team: TeamInfo; record: TeamRecord | null; next: GameView | null; seed: number | null }[];
    }[];
  }[];
}

/** `GET /api/pages/equipes/{abbr}` (404 : équipe introuvable). */
export interface TeamPage {
  title: string;
  spoilers: SpoilerMode;
  abbr: string;
  team: TeamInfo;
  today: string;
  upcoming_count: number;
  next_game: GameView | null;
  upcoming_rest: GameView[];
  finished_count: number;
  form: GameView[];
  recent: GameView[];
  replays_count: number;
  replays: GameView[];
  summary: {
    season: number | null;
    total: TeamRecord;
    home: TeamRecord;
    road: TeamRecord;
    streak: string;
    streak_win: boolean | null;
  };
  seed: number | null;
  pct: number | null;
}

/** `GET /api/pages/classement`. */
export interface StandingsPage {
  conferences: Standings;
}

/** Moteur de transcription embarqué (Paramètres). */
export type TranscribeEngine = 'parakeet' | 'whisper' | 'whisper-large';
export type DubVoiceMode = 'original' | 'duo' | 'minimax';
/** « Moteur de traduction » (Paramètres). */
export type TranslateSettingsView = {
  /** Moteur réellement utilisé. */
  engine: 'local' | 'minimax';
  /** Choix enregistré ; null : automatique. */
  choice: 'local' | 'minimax' | null;
  /** Modèle embarqué (Ollama). */
  localModel: string;
  models: { id: string; label: string }[];
  /** Modèle réellement utilisé. */
  model: string;
  /** Serveur externe imposé (TRANSLATE_URL), sinon null. */
  override: string | null;
};

/** `GET /api/pages/parametres`. */
export interface SettingsPage {
  user: { id: number; username: string; role: UserRole };
  admin: boolean;
  admin_data: {
    users: PublicUser[];
    auto_translate: boolean;
    transcribe_engine: TranscribeEngine;
    dub_voice_mode: DubVoiceMode;
    dub_pronunciations: string;
    /** Pourquoi ce choix n'est pas appliqué (TRANSCRIBE_URL, TRANSCRIBE_MODEL…), sinon null. */
    transcribe_engine_override: string | null;
    translate: TranslateSettingsView;
    /** Une clé MiniMax est-elle enregistrée ? */
    minimax_key_set: boolean;
    /** « Noms à respecter » (un par ligne). */
    extra_names: string;
    /** Modèle MiniMax de reprise des lignes mal traduites ; null : aucun. */
    translate_repair_model: string | null;
    /** Connexions simultanées vers ok.ru pour l'audio d'un tronçon (1 à 32). */
    fetch_parallel: number;
    minimax: MinimaxSettingsView;
    /** Réglages de vitesse de la traduction locale. */
    translate_tuning: TranslateTuningView;
    /** Bilans des derniers matchs traduits, le plus récent d'abord. */
    translate_runs: TranslateRun[];
    /** Bilans des derniers doublages (VF doublée), le plus récent d'abord. */
    dub_runs: DubRun[];
  } | null;
  version: { commit: string | null; builtAt: string | null };
  version_text: string;
}

/** Ligne du classement d'un groupe de la NBA Cup. */
export interface CupGroupRow {
  abbr: string;
  wins: number;
  losses: number;
  /** Points marqués, encaissés, différence. */
  pf: number;
  pa: number;
  diff: number;
  /** Qualifié pour les quarts (connu une fois la phase de groupes finie). */
  qualified: boolean;
}

/** `GET /api/pages/nba-cup` : NBA Cup de la saison la plus récente. */
export interface NbaCupPage {
  spoilers: SpoilerMode;
  today: string;
  season: number | null;
  /** Nombre de matchs de NBA Cup connus pour la saison. */
  total: number;
  conferences: {
    conference: 'Est' | 'Ouest';
    /** Toute la phase de groupes de la conférence est jouée. */
    complete: boolean;
    groups: { name: string; played: number; total: number; rows: CupGroupRow[] }[];
  }[];
  /** Phase finale : `null` = affiche pas encore connue. */
  bracket: { quarter: (GameView | null)[]; semi: (GameView | null)[]; final: (GameView | null)[] };
  champion: string | null;
  upcoming: GameView[];
  results: GameView[];
}

/** Club Euroleague (API officielle de l'Euroleague). */
export interface EuroClub {
  code: string;
  /** Code court de trois lettres (affichage mobile). */
  tv: string;
  /** Nom usuel (« Real Madrid ») et nom complet (avec sponsor). */
  name: string;
  full: string;
  crest: string | null;
}

/** Match d'Euroleague, heure de Paris. */
export interface EuroGame {
  code: number;
  phase: string;
  round: number | null;
  round_label: string;
  utc: string;
  day_paris: string;
  time_paris: string;
  played: boolean;
  /** `pending` : heure passée, score officiel pas encore publié. */
  status: 'scheduled' | 'live' | 'pending' | 'final';
  home: EuroClub & { score: number | null };
  away: EuroClub & { score: number | null };
  venue: string | null;
  /** Diffusion beIN SPORTS (guide des programmes), absente si inconnue. */
  tv_fr?: TvFr[];
}

/** Ligne du classement officiel de l'Euroleague. */
export interface EuroStandingRow extends EuroClub {
  position: number;
  played: number;
  wins: number;
  losses: number;
  pct: string;
  pf: number;
  pa: number;
  diff: number;
  home: string;
  road: string;
  /** Cinq derniers matchs, du plus ancien au plus récent : 'W' ou 'L'. */
  form: string[];
}

/** `GET /api/pages/euroleague` : saison en cours (cache de 10 min). */
export interface EuroleaguePage {
  spoilers: SpoilerMode;
  today: string;
  /** « 2026-27 ». */
  season: string;
  /** L'API de l'Euroleague a répondu au moins une fois. */
  available: boolean;
  total: number;
  played: number;
  /** Deux prochaines journées (matchs en cours compris). */
  upcoming: EuroGame[];
  /** Deux dernières journées jouées, le plus récent d'abord. */
  results: EuroGame[];
  standings: EuroStandingRow[];
  /** Journée du classement affiché. */
  standings_round: number | null;
}

/** Réglages de vitesse de la traduction locale (Paramètres). */
export interface TranslateTuningView {
  /** Lots traduits en même temps par Ollama. */
  parallel: number;
  parallelDefault: number;
  prompt: 'complet' | 'court';
  /** Réponse compacte imposée par schéma. */
  compact: boolean;
}

/** Bilan du dernier travail de doublage (VF doublée) d'un match. */
export interface DubRun {
  matchId: number | null;
  at: string;
  label: string | null;
  /** Répliques dites. */
  lines: number;
  /** Répliques générées par voix depuis le début de ce doublage. */
  linesByVoice?: Record<string, number>;
  /** Secondes de voix synthétisées. */
  voiceSeconds: number;
  computeSeconds: number;
  /** Secondes de voix produites par seconde de calcul. */
  speed: number | null;
  /** Répliques pour lesquelles le moteur a retenu une seconde prise. */
  retakes?: number;
  /** Répliques accélérées pour tenir dans leur place. */
  accelerated: number;
  /** Répliques décalées après la place prévue. */
  shifted: number;
  failed: number;
  chunks: number;
  chunksTotal: number;
  voicesCloned: number;
  voicesPreset: number;
  seconds: number;
  finished: boolean;
  device: string | null;
}

/** Bilan du dernier travail de traduction d'un match. */
export interface TranslateRun {
  matchId: number | null;
  /** Date du bilan (ISO). */
  at: string;
  label: string | null;
  translateModel: string;
  transcribeModel: string;
  parallel: number;
  prompt: 'complet' | 'court';
  compact: boolean;
  numCtx: number | null;
  /** Place du modèle sur la carte graphique (Ollama embarqué). */
  gpu: string | null;
  chunks: number;
  chunksTotal: number;
  seconds: number;
  /** Minutes de vidéo traduites par minute de calcul. */
  speed: number | null;
  /** Le match a été traduit jusqu'au bout par ce travail. */
  finished: boolean;
  stats: {
    requests: number;
    failed: number;
    mtRetries?: number;
    wholeRetries: number;
    targetedRetries: number;
    splits: number;
    plain: number;
    repairs: number;
    outputTokens: number;
    tokensPerSec: number | null;
    promptTokens: number;
    promptSec: number;
    requestSec: number;
  };
}
