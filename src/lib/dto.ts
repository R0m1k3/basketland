/**
 * Contrat de l'interface avec l'API Rust (`GET /api/pages/…`, `/api/activity`,
 * `/api/admin/…`) : les formes JSON que `server/src/pages.rs`, `present.rs` et
 * `routes_*.rs` produisent. Une seule source de types pour l'interface ;
 * elle n'importe plus rien de l'ancien code serveur TypeScript.
 */

/** Match de la NBA Cup : phase du tournoi. */
export interface CupInfo {
  round: 'group' | 'quarter' | 'semi' | 'final';
  /** « Phase de groupes », « Quart de finale », « Demi-finale », « Finale ». */
  label: string;
}

/** Diffusion en France : beIN SPORTS (guide des programmes) ou Prime Video. */
export interface TvFr {
  /** « beIN SPORTS 1 », « beIN SPORTS MAX 4 », « Prime Video ». */
  name: string;
  kind: 'bein' | 'prime';
  /** Direct (sinon différé). */
  live: boolean;
}

export interface MatchDto {
  id: number;
  espn_id: string;
  league: string;
  season: number;
  season_type: string;
  date_utc: string;
  date_paris: string;
  day_paris: string;
  time_paris: string;
  timezone: string;
  status: string;
  status_detail: string;
  period: number;
  clock_display: string;
  home: { abbr: string; name: string; score: number | null; logo: string };
  away: { abbr: string; name: string; score: number | null; logo: string };
  venue: string;
  broadcast: string;
  stats_available: boolean;
  video: {
    available: boolean;
    ok_id: string | null;
    duration: number | null;
    /** 'hls' (playlist proxifiée) ou 'mp4' (MP4 progressif relayé, en attendant le HLS). */
    kind: 'hls' | 'mp4' | null;
    /** URL à donner au lecteur, selon `kind` ; null sans replay. */
    src: string | null;
    /** = `src` quand kind = 'hls', sinon null (compatibilité). */
    master: string | null;
    checked_at: string | null;
  };
  /** Présent seulement pour un match de la NBA Cup. */
  cup?: CupInfo;
  /** Présent seulement si le match est diffusé en France. */
  tv_fr?: TvFr[];
}

export type VfState =
  | { state: 'ready' }
  | { state: 'running'; pct: number }
  | { state: 'partial'; pct: number }
  | { state: 'none' };

export interface GameView extends MatchDto {
  /** Fiche de stats joueurs disponible en base. */
  hasStats: boolean;
  /** Replay vidéo disponible. */
  hasReplay: boolean;
  /** Commentaires traduits en français disponibles (piste prête pour la vidéo actuelle). */
  hasVf: boolean;
  /**
   * État de la VF (replays seulement) : prête, en cours de traduction, en
   * partie traduite (`pct` = part du match), ou pas encore commencée.
   */
  vf: VfState;
}

export interface DayCount {
  total: number;
  final: number;
  live: number;
  replays: number;
}

export interface TeamRecord {
  wins: number;
  losses: number;
}

export interface LinescorePeriod {
  period: number;
  /** Libellé court : « 1 » … « 4 », « P1 », « P2 »… */
  label: string;
  away: number;
  home: number;
}

export interface Linescore {
  periods: LinescorePeriod[];
  away: number;
  home: number;
}

export interface StandingRow {
  conference: string;
  abbr: string;
  name: string;
  wins: number;
  losses: number;
  pct: string;
  gb: string;
  streak: string;
  home: string;
  road: string;
  last10: string;
  seed: number;
  diff: string;
}

export type UserRole = 'admin' | 'user';

/** Utilisateur sans son empreinte de mot de passe : seule forme qui sort du serveur. */
export interface PublicUser {
  id: number;
  username: string;
  role: UserRole;
  created_at: string;
  last_login_at: string | null;
}

export interface ActivityMatch {
  id: number;
  away: string;
  home: string;
  awayName: string;
  homeName: string;
}

export interface ActivityTask {
  kind: 'traduction' | 'analyse';
  match: ActivityMatch;
  /** Étape en clair (« Transcription des commentateurs », « Analyse : balayage »…). */
  label: string;
  /** Avancement 0-100, ou null si inconnu. */
  pct: number | null;
  /** En pause : une vidéo est regardée. */
  paused: boolean;
  /** Le match est regardé en ce moment (traduction à la demande). */
  watched: boolean;
}

export interface Activity {
  tasks: ActivityTask[];
  queued: { kind: 'traduction' | 'analyse'; match: ActivityMatch }[];
  /** Une vidéo est regardée : les tâches de fond attendent. */
  watching: boolean;
}

export interface OpenAiSettingsView {
  /** Une clé est enregistrée. */
  keySet: boolean;
  /** Forme masquée de la clé (jamais la clé complète), ou null. */
  keyMasked: string | null;
  /** Modèle saisi, ou null (valeur par défaut côté traduction). */
  model: string | null;
}

export interface MinimaxSettingsView {
  /** Une clé est enregistrée dans la page Paramètres. */
  keySet: boolean;
  /** Forme masquée de la clé enregistrée, ou null. */
  keyMasked: string | null;
  /** Une clé est donnée par la variable MINIMAX_API_KEY (utilisée faute de clé enregistrée). */
  envKey: boolean;
  /** Traduction des commentaires par MiniMax demandée (sert dès qu'une clé est là). */
  translate: boolean;
  /** Modèle texte de la traduction. */
  translateModel: string;
}
