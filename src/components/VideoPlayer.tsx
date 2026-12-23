'use client';

import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type HlsType from 'hls.js';
import type { ErrorData, HlsConfig } from 'hls.js';
import TeamLogo from '@/components/ui/TeamLogo';
import {
  DEFAULT_SUB_DELAY,
  minReadTime,
  readDuration,
  usePlayback,
  useScreenLines,
  voiceClass,
  voiceCount,
  type Subtitle,
} from '@/components/match/playback';
import { stripScores, useNoSpoil } from '@/components/match/spoiler';
import { fmtTime, qualityLabel as formatQualityLabel } from '@/components/match/format';
import { toWebVtt } from '@/components/match/webvtt';
import { useDubPlayer } from '@/components/match/useDubPlayer';
import { DUCK_LEVEL, type DubState } from '@/components/match/dubPlayer';
import { teamInfo } from '@/lib/teams';
import { hasNativePlayer, isApp, isTvApp, onBack, onMediaAction, playNative, reportMediaState } from '@/lib/appBridge';
import { move as moveFocus } from '@/lib/spatialNav';

export type { Subtitle };

export interface Marker {
  t: number;
  label: string;
}

interface Props {
  kind: 'hls' | 'mp4' | null;
  src: string | null;
  subtitles: Subtitle[];
  /** Repères affichés sur la barre de progression (début de chaque quart). */
  markers?: Marker[];
  awayAbbr: string;
  homeAbbr: string;
  durationHint?: number | null;
  /** Identifiant du match : sert à la VF doublée (manifeste /api/matches/[id]/dub). */
  matchId?: number;
  /** Une correction de sous-titre peut avoir retiré le son d’un tronçon. */
  dubRevision?: number;
}

type SubSize = 'S' | 'M' | 'L' | 'XL';
/** Position de la VF : en haut (défaut, dégage le bandeau du score) ou en bas. */
type SubPos = 'bas' | 'haut';
type Quality = 'auto' | number;
interface LevelOption {
  height: number;
  label: string;
}

const SUB_SCALE: Record<SubSize, number> = { S: 0.8, M: 1, L: 1.22, XL: 1.5 };
const SPEEDS = [1, 1.25, 1.5, 2];

/**
 * Réglages hls.js pour un VOD servi par notre proxy (et non un direct) :
 * - tampon avant d'au moins 90 s, davantage pour les qualités légères
 *   (jusqu'à 90 Mo, plafonné à 180 s) : de quoi traverser un passage à vide
 *   d'ok.ru. Le proxy précharge en plus ~90 s au-delà de ce que le lecteur
 *   a demandé, dans la RAM du NAS et non dans celle du navigateur ;
 * - 30 s gardées en arrière pour revoir une action ; au-delà, le segment
 *   revient du cache du proxy. Avant (jusqu'à 120 s devant + 60 s
 *   derrière), le 1080p dépassait le quota MSE de Chrome (~150 Mo) et
 *   déclenchait des purges du tampon en pleine lecture ;
 * - démarrage anticipé du premier segment (`startFragPrefetch`) ;
 * - ABR stable : estimation initiale 5 Mb/s (départ en 720p), montée en
 *   qualité seulement avec le double du débit visé (`abrBandWidthUpFactor`
 *   0,5) et moyenne lente sur 25 s — les segments servis par le cache du
 *   proxy arrivent à la vitesse du réseau local et gonflent l'estimation ;
 *   la moyenne rapide (4 s) garde une descente vive quand ok.ru ralentit ;
 * - qualité plafonnée à la taille du lecteur (inutile de charger du 1080p
 *   dans une vignette de 390 px) — en Auto seulement ;
 * - qualité choisie à la main conservée après une erreur de segment
 *   (`preserveManualLevelOnError`). Par défaut, hls.js repasse en Auto au
 *   premier segment en échec (fréquent quand ok.ru ralentit) : le menu
 *   affichait toujours « 720p » mais l'image restait dégradée ;
 * - délais compatibles avec les reprises du proxy (il relance lui-même
 *   ok.ru après ~8 s sans réponse ou 5 s sans données) ; nouvelles
 *   tentatives avec backoff exponentiel — une nouvelle tentative rejoint le
 *   téléchargement déjà en cours côté serveur, elle ne coûte rien.
 */
const HLS_CONFIG: Partial<HlsConfig> = {
  enableWorker: true,
  lowLatencyMode: false,
  autoStartLoad: false,
  startFragPrefetch: true,
  maxBufferLength: 90,
  maxMaxBufferLength: 180,
  maxBufferSize: 90 * 1000 * 1000,
  backBufferLength: 30,
  maxBufferHole: 0.5,
  nudgeMaxRetry: 8,
  abrEwmaDefaultEstimate: 5_000_000,
  abrBandWidthFactor: 0.9,
  abrBandWidthUpFactor: 0.5,
  abrEwmaFastVoD: 4,
  abrEwmaSlowVoD: 25,
  capLevelToPlayerSize: true,
  preserveManualLevelOnError: true,
  testBandwidth: false,
  fragLoadPolicy: {
    default: {
      maxTimeToFirstByteMs: 20_000,
      maxLoadTimeMs: 60_000,
      timeoutRetry: { maxNumRetry: 6, retryDelayMs: 500, maxRetryDelayMs: 4_000, backoff: 'exponential' },
      errorRetry: { maxNumRetry: 6, retryDelayMs: 1_000, maxRetryDelayMs: 8_000, backoff: 'exponential' },
    },
  },
  manifestLoadPolicy: {
    default: {
      // Le master peut exiger une résolution complète de l'embed ok.ru, et
      // une erreur de manifeste est fatale (le lecteur ne la relance pas).
      maxTimeToFirstByteMs: 20_000,
      maxLoadTimeMs: 30_000,
      timeoutRetry: { maxNumRetry: 2, retryDelayMs: 500, maxRetryDelayMs: 2_000 },
      errorRetry: { maxNumRetry: 3, retryDelayMs: 1_500, maxRetryDelayMs: 6_000, backoff: 'exponential' },
    },
  },
  playlistLoadPolicy: {
    default: {
      maxTimeToFirstByteMs: 20_000,
      maxLoadTimeMs: 30_000,
      timeoutRetry: { maxNumRetry: 2, retryDelayMs: 500, maxRetryDelayMs: 2_000 },
      errorRetry: { maxNumRetry: 3, retryDelayMs: 1_000, maxRetryDelayMs: 6_000, backoff: 'exponential' },
    },
  },
};

// --- préférences locales (try/catch : stockage parfois indisponible)
function readPref(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}
function writePref(key: string, value: string | null) {
  try {
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
  } catch {
    /* sans stockage, le réglage vaut pour la session */
  }
}

/** Qualité MP4 d'ok.ru proposée par le serveur (`/api/video/<id>/qualities`). */
interface Mp4Quality {
  name: string;
  height: number;
}

/** Qualité MP4 la plus proche (par le bas) d'une hauteur, sinon la plus légère. */
function mp4ForHeight(list: Mp4Quality[], height: number): Mp4Quality | null {
  const below = list.filter((q) => q.height <= height).sort((a, b) => b.height - a.height);
  return below[0] ?? [...list].sort((a, b) => a.height - b.height)[0] ?? null;
}

/** Index du niveau le plus proche (par le bas) d'une hauteur donnée. */
function levelForHeight(levels: { height: number }[], height: number): number {
  let best = -1;
  levels.forEach((l, i) => {
    if (l.height <= height && (best < 0 || l.height > levels[best].height)) best = i;
  });
  if (best < 0 && levels.length) {
    best = levels.reduce((acc, l, i) => (l.height < levels[acc].height ? i : acc), 0);
  }
  return best;
}

function errorMessage(data: ErrorData): string {
  const code = (data.response as { code?: number } | undefined)?.code;
  if (data.details === 'manifestLoadError' || data.details === 'manifestLoadTimeOut') {
    if (code === 403) return 'La source vidéo refuse la connexion (403). Le lien a peut-être expiré : réessayez dans un instant.';
    if (code === 404) return 'Replay introuvable chez la source (404).';
    return `La source vidéo ne répond pas${code ? ` (erreur ${code})` : ''}.`;
  }
  if (data.type === 'networkError') return 'Connexion au flux perdue. Vérifiez votre réseau puis réessayez.';
  if (data.type === 'mediaError') return 'Le navigateur n’arrive pas à décoder ce flux.';
  return 'Erreur de lecture du flux.';
}

/**
 * Lecteur « mode cinéma » : HLS (hls.js, ou natif sans MSE) ou MP4
 * progressif, contrôles maison, sous-titres français superposés.
 *
 * Les contrôles maison sont nécessaires : le plein écran natif de <video>
 * masquerait la VF superposée. Ici le plein écran porte sur le conteneur.
 *
 * Aucune donnée temporelle ne passe par l'état React de ce composant : la
 * barre de progression et le chrono s'abonnent à l'horloge `Playback`.
 */
export default function VideoPlayer({ kind, src, subtitles, markers = [], awayAbbr, homeAbbr, durationHint, matchId, dubRevision }: Props) {
  const playback = usePlayback();
  const shellRef = useRef<HTMLDivElement>(null);
  const videoRef = useRef<HTMLVideoElement>(null);
  const hlsRef = useRef<HlsType | null>(null);
  const wantLoadRef = useRef(false);
  const startLoadRef = useRef<() => void>(() => undefined);
  /** MP4 en cours : adresse de base, qualités possibles, défaut et choix. */
  const mp4Ref = useRef<{ src: string; list: Mp4Quality[]; def: string | null; cur: string | null } | null>(null);
  /** Mesure « clic → lecture » : instant du clic (0 : rien en cours), déjà envoyée. */
  const startRef = useRef({ at: 0, sent: false });

  const [reloadKey, setReloadKey] = useState(0);
  const [started, setStarted] = useState(false);
  const [paused, setPaused] = useState(true);
  const [waiting, setWaiting] = useState(false);
  const [ended, setEnded] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [levels, setLevels] = useState<LevelOption[]>([]);
  const [quality, setQuality] = useState<Quality>('auto');
  const [activeHeight, setActiveHeight] = useState<number | null>(null);
  const [muted, setMuted] = useState(false);
  const [volume, setVolume] = useState(1);
  const [speed, setSpeed] = useState(1);
  const [fullscreen, setFullscreen] = useState(false);
  const fsRef = useRef(false);
  const [controlsShown, setControlsShown] = useState(true);
  const [menuOpen, setMenuOpen] = useState(false);
  const [vfOn, setVfOn] = useState(true);
  const [subSize, setSubSize] = useState<SubSize>('M');
  // VF en haut par défaut : plus facile à suivre, et le bandeau du score (en bas) reste dégagé.
  const [subPos, setSubPos] = useState<SubPos>('haut');
  const [subDelay, setSubDelay] = useState(DEFAULT_SUB_DELAY);
  // Une couleur par commentateur (voix reconnues pendant la transcription).
  const [voiceColors, setVoiceColors] = useState(true);
  const voices = useMemo(() => voiceCount(subtitles), [subtitles]);
  const [resumeAt, setResumeAt] = useState<number | null>(null);
  // VF doublée (voix française de synthèse) : indépendante des sous-titres. Jouée d'office dès
  // qu'elle est prête ; le choix « VO » est mémorisé (bl:dub = 0).
  const [dubOn, setDubOn] = useState(true);
  const [roomLevel, setRoomLevel] = useState(DUCK_LEVEL);
  const { state: dub, unlock: unlockDub, getVolume, setVolume: changeVolume } = useDubPlayer(videoRef, matchId ?? null, dubOn, dubRevision, roomLevel);
  // Appli TV : télécommande (le cadre du lecteur prend le focus, voir plus bas).
  const [tv, setTv] = useState(false);
  useEffect(() => setTv(isTvApp()), []);

  const posKey = src ? `bl:pos:${src}` : null;

  // Préférences mémorisées.
  useEffect(() => {
    const s = readPref('bl:subsize');
    if (s === 'S' || s === 'M' || s === 'L' || s === 'XL') setSubSize(s);
    if (readPref('bl:subpos') === 'bas') setSubPos('bas');
    const d = Number(readPref('bl:subdelay'));
    if (readPref('bl:subdelay') !== null && Number.isFinite(d)) setSubDelay(Math.max(-5, Math.min(10, d)));
    if (readPref('bl:vf') === '0') setVfOn(false);
    if (readPref('bl:voices') === '0') setVoiceColors(false);
    if (readPref('bl:dub') === '0') setDubOn(false);
    const room = Number(readPref('bl:room'));
    if (ROOM_LEVELS.includes(room)) setRoomLevel(room);
    const q = readPref('bl:quality');
    if (q && q !== 'auto' && Number.isFinite(Number(q))) setQuality(Number(q));
    if (posKey) {
      const p = Number(readPref(posKey));
      if (Number.isFinite(p) && p > 30) setResumeAt(p);
    }
  }, [posKey]);

  // Branche l'horloge partagée sur l'élément vidéo.
  useEffect(() => {
    const v = videoRef.current;
    if (!v) return;
    return playback.attach(v);
  }, [playback]);

  useEffect(() => {
    playback.setSubtitles(subtitles);
  }, [playback, subtitles]);

  // Retard d'affichage de la VF (réglage « Synchro de la VF »).
  useEffect(() => {
    playback.setSubtitleDelay(subDelay);
  }, [playback, subDelay]);

  /**
   * Change de fichier MP4 (`null` : qualité par défaut du serveur) en gardant
   * la position et l'état lecture / pause.
   */
  const switchMp4 = useCallback((name: string | null) => {
    const v = videoRef.current;
    const m = mp4Ref.current;
    if (!v || !m) return;
    const height = m.list.find((q) => q.name === (name ?? m.def))?.height ?? null;
    setActiveHeight(height);
    if (name === m.cur) return;
    m.cur = name;
    const t = v.currentTime;
    const play = !v.paused;
    const resume = () => {
      v.removeEventListener('loadedmetadata', resume);
      if (t > 0) v.currentTime = t;
      if (play) void v.play().catch(() => undefined);
    };
    v.addEventListener('loadedmetadata', resume);
    setError(null);
    v.src = name ? `${m.src}?q=${encodeURIComponent(name)}` : m.src;
  }, []);

  /**
   * Chargement du flux. Dépendances : la source (et le bouton « Réessayer »)
   * UNIQUEMENT — un re-rendu ne doit jamais détruire l'instance hls.js.
   */
  useEffect(() => {
    const video = videoRef.current;
    if (!video || !src || !kind) return;
    let disposed = false;
    setError(null);
    setLevels([]);
    startRef.current = { at: 0, sent: false };

    if (kind === 'mp4') {
      video.preload = 'metadata';
      const m = { src, list: [] as Mp4Quality[], def: null as string | null, cur: null as string | null };
      mp4Ref.current = m;
      startLoadRef.current = () => undefined;
      // Qualité choisie à la main : le fichier n'est chargé qu'une fois la
      // qualité connue, directement avec `?q=` (sinon le début du fichier
      // par défaut était téléchargé pour rien, puis celui de la qualité).
      const pref = readPref('bl:quality');
      const manual = !!pref && pref !== 'auto' && Number.isFinite(Number(pref));
      // Clic arrivé avant les qualités : la lecture part dès que la source est posée.
      const load = (url: string) => {
        video.src = url;
        if (startRef.current.at) void video.play().catch(() => undefined);
      };
      if (!manual) video.src = src;
      const fallback = () => {
        if (!disposed && manual && !video.getAttribute('src')) load(src);
      };
      // Qualités du replay : menu « Qualité » et choix mémorisé appliqué.
      fetch(src.replace(/file\.mp4$/, 'qualities'), { credentials: 'same-origin' })
        .then((r) => (r.ok ? r.json() : null))
        .then((d: { qualities?: Mp4Quality[]; default?: string | null } | null) => {
          if (disposed || !d) return fallback();
          m.list = (d.qualities ?? []).filter((q) => q.height > 0);
          m.def = d.default ?? null;
          setLevels(m.list.map((q) => ({ height: q.height, label: `${q.height}p` })));
          const pick = manual ? mp4ForHeight(m.list, Number(pref)) : null;
          const name = pick && pick.name !== m.def ? pick.name : null;
          if (manual && !video.getAttribute('src')) {
            m.cur = name;
            setActiveHeight(m.list.find((q) => q.name === (name ?? m.def))?.height ?? null);
            load(name ? `${src}?q=${encodeURIComponent(name)}` : src);
          } else switchMp4(name);
        })
        .catch(fallback);
      return () => {
        disposed = true;
        mp4Ref.current = null;
        video.removeAttribute('src');
        video.load();
      };
    }

    let netRetries = 0;
    let mediaRecoveries = 0;
    let retryTimer: ReturnType<typeof setTimeout> | undefined;
    let cleanupDiag = () => {};
    let nativeSrc = false; // HLS natif (iOS) : `video.src` posé à la main

    (async () => {
      // Version « light » (≈ 40 % de script en moins) : le lecteur n'utilise ni
      // les sous-titres ou pistes audio de hls.js (VF superposée maison), ni
      // EME/DRM, ni CMCD ; ok.ru sert un master simple, sans EXT-X-MEDIA.
      const { default: Hls } = await import('hls.js/light');
      if (disposed) return;
      if (!Hls.isSupported()) {
        // iOS ancien : HLS natif.
        if (video.canPlayType('application/vnd.apple.mpegurl')) {
          video.preload = 'metadata';
          video.src = src;
          nativeSrc = true;
        } else setError('Ce navigateur ne sait pas lire ce flux vidéo.');
        return;
      }
      const hls = new Hls(HLS_CONFIG);
      hlsRef.current = hls;
      let loading = false;
      startLoadRef.current = () => {
        if (loading || !hls.levels.length) return;
        loading = true;
        hls.startLoad(-1);
      };

      hls.on(Hls.Events.MANIFEST_PARSED, () => {
        const opts = [...new Set(hls.levels.map((l) => l.height).filter((h) => h > 0))]
          .sort((a, b) => b - a)
          .map((h) => ({ height: h, label: `${h}p` }));
        setLevels(opts);
        const pref = readPref('bl:quality');
        const manual = pref && pref !== 'auto' ? levelForHeight(hls.levels, Number(pref)) : -1;
        if (manual >= 0) {
          hls.startLevel = manual;
          hls.currentLevel = manual;
        } else {
          // Départ vers 720p : net d'emblée sans trop attendre le 1er segment.
          hls.startLevel = levelForHeight(hls.levels, 720);
        }
        if (wantLoadRef.current) startLoadRef.current();
      });
      hls.on(Hls.Events.LEVEL_SWITCHED, (_e, d) => {
        setActiveHeight(hls.levels[d.level]?.height ?? null);
      });
      hls.on(Hls.Events.FRAG_BUFFERED, () => {
        netRetries = 0;
        mediaRecoveries = 0;
      });
      hls.on(Hls.Events.ERROR, (_e, data) => {
        if (!data.fatal) return;
        const manifest = data.details === 'manifestLoadError' || data.details === 'manifestLoadTimeOut' || data.details === 'manifestParsingError';
        if (data.type === Hls.ErrorTypes.NETWORK_ERROR && !manifest && netRetries < 5) {
          // Coupure réseau / proxy : on relance le chargement avec backoff.
          const delay = Math.min(8000, 1000 * 2 ** netRetries++);
          clearTimeout(retryTimer);
          retryTimer = setTimeout(() => !disposed && hls.startLoad(), delay);
          return;
        }
        if (data.type === Hls.ErrorTypes.MEDIA_ERROR && mediaRecoveries < 2) {
          // 1re fois : récupération simple ; 2e : bascule du codec audio.
          if (mediaRecoveries++ === 1) hls.swapAudioCodec();
          hls.recoverMediaError();
          return;
        }
        setError(errorMessage(data));
        hls.destroy();
        hlsRef.current = null;
        // Instance détruite : un survol ou un clic ne doit plus la relancer.
        startLoadRef.current = () => undefined;
      });
      // Diagnostic : un gel de plus d'1,5 s en lecture (pas un saut, pas le
      // démarrage) est signalé au serveur, qui l'écrit dans les logs avec la
      // qualité et le débit estimé — pour savoir d'où viennent les gels.
      let waitingAt = 0;
      let seekingNow = false;
      const onWaiting = () => {
        if (!seekingNow && video.currentTime > 1) waitingAt = performance.now();
      };
      const onSeeking = () => {
        seekingNow = true;
        waitingAt = 0;
      };
      const onSeeked = () => {
        seekingNow = false;
      };
      const onResume = () => {
        if (!waitingAt) return;
        const ms = performance.now() - waitingAt;
        waitingAt = 0;
        if (ms < 1500) return;
        const lvl = hls.levels[hls.currentLevel];
        let ahead = 0;
        for (let i = 0; i < video.buffered.length; i++) if (video.currentTime >= video.buffered.start(i) - 0.5) ahead = video.buffered.end(i) - video.currentTime;
        const body = JSON.stringify({
          ms: Math.round(ms),
          t: Math.round(video.currentTime),
          height: lvl?.height ?? null,
          bitrate: lvl?.bitrate ?? null,
          estimate: Math.round(hls.bandwidthEstimate || 0),
          ahead: Math.round(ahead * 10) / 10,
        });
        try {
          navigator.sendBeacon?.('/api/diag/stall', new Blob([body], { type: 'text/plain' }));
        } catch {
          /* diagnostic facultatif */
        }
      };
      video.addEventListener('waiting', onWaiting);
      video.addEventListener('seeking', onSeeking);
      video.addEventListener('seeked', onSeeked);
      video.addEventListener('playing', onResume);
      cleanupDiag = () => {
        video.removeEventListener('waiting', onWaiting);
        video.removeEventListener('seeking', onSeeking);
        video.removeEventListener('seeked', onSeeked);
        video.removeEventListener('playing', onResume);
      };
      hls.loadSource(src);
      hls.attachMedia(video);
    })().catch((e: unknown) => {
      if (!disposed) setError(`Chargement du lecteur impossible : ${(e as Error).message}`);
    });

    return () => {
      disposed = true;
      cleanupDiag();
      clearTimeout(retryTimer);
      hlsRef.current?.destroy();
      hlsRef.current = null;
      startLoadRef.current = () => undefined;
      if (nativeSrc) {
        // Sans cela, iOS garde la connexion ouverte sur l'ancienne source.
        video.removeAttribute('src');
        video.load();
      }
    };
  }, [src, kind, reloadKey, switchMp4]);

  /**
   * Diagnostic « clic → lecture » : au premier `playing` après le clic, une
   * ligne dans les journaux du serveur (et la console), pour mesurer le
   * démarrage sur la vraie TV / le vrai PC.
   */
  const reportStart = useCallback((v: HTMLVideoElement) => {
    const s = startRef.current;
    if (!s.at || s.sent) return;
    s.sent = true;
    const ms = Math.round(performance.now() - s.at);
    s.at = 0;
    const mode = hlsRef.current ? 'hls' : mp4Ref.current ? 'mp4' : 'natif';
    const body = JSON.stringify({ kind: 'start', ms, mode, height: v.videoHeight || null, t: Math.round(v.currentTime) });
    console.info(`[lecteur] clic → lecture : ${ms} ms (${mode}${v.videoHeight ? ` ${v.videoHeight}p` : ''})`);
    try {
      navigator.sendBeacon?.('/api/diag/stall', new Blob([body], { type: 'text/plain' }));
    } catch {
      /* diagnostic facultatif */
    }
  }, []);

  /** Intention de lecture (survol, focus, clic) : on commence à charger. */
  const warmUp = useCallback(() => {
    wantLoadRef.current = true;
    startLoadRef.current();
  }, []);

  // Événements de l'élément vidéo + surveillance des blocages de tampon.
  useEffect(() => {
    const v = videoRef.current;
    if (!v) return;
    let stallTimer: ReturnType<typeof setTimeout> | undefined;
    let lastSave = 0;

    const clearStall = () => clearTimeout(stallTimer);
    const onWaiting = () => {
      setWaiting(true);
      clearStall();
      // Relance si l'attente se prolonge : saut d'un trou de tampon, puis
      // relance du chargement.
      stallTimer = setTimeout(() => {
        if (v.paused || v.readyState >= 3) return;
        const t = v.currentTime;
        for (let i = 0; i < v.buffered.length; i++) {
          const start = v.buffered.start(i);
          if (start > t && start - t < 2) {
            v.currentTime = start + 0.05;
            return;
          }
        }
        hlsRef.current?.startLoad(t);
      }, 4000);
    };
    const onPlaying = () => {
      clearStall();
      reportStart(v);
      setWaiting(false);
      setStarted(true);
      setEnded(false);
      setError(null);
    };
    const onPlay = () => setPaused(false);
    const onPause = () => setPaused(true);
    const onEnded = () => setEnded(true);
    const onVolume = () => {
      setMuted(v.muted);
      setVolume(getVolume());
    };
    const onError = () => {
      const code = v.error?.code;
      if (!code) return;
      setError(code === 4 ? 'Format vidéo non pris en charge ou source indisponible.' : 'Erreur de lecture du flux.');
    };
    const onTimeUpdate = () => {
      // Mémorise la position (reprise à la prochaine visite), au plus toutes les 10 s.
      if (!posKey) return;
      const now = Date.now();
      if (now - lastSave < 10_000) return;
      lastSave = now;
      const d = v.duration;
      if (v.currentTime > 30 && (!Number.isFinite(d) || v.currentTime < d - 60)) writePref(posKey, String(Math.floor(v.currentTime)));
      else if (Number.isFinite(d) && v.currentTime >= d - 60) writePref(posKey, null);
    };
    v.addEventListener('waiting', onWaiting);
    v.addEventListener('playing', onPlaying);
    v.addEventListener('canplay', clearStall);
    v.addEventListener('play', onPlay);
    v.addEventListener('pause', onPause);
    v.addEventListener('ended', onEnded);
    v.addEventListener('volumechange', onVolume);
    v.addEventListener('error', onError);
    v.addEventListener('timeupdate', onTimeUpdate);
    return () => {
      clearStall();
      v.removeEventListener('waiting', onWaiting);
      v.removeEventListener('playing', onPlaying);
      v.removeEventListener('canplay', clearStall);
      v.removeEventListener('play', onPlay);
      v.removeEventListener('pause', onPause);
      v.removeEventListener('ended', onEnded);
      v.removeEventListener('volumechange', onVolume);
      v.removeEventListener('error', onError);
      v.removeEventListener('timeupdate', onTimeUpdate);
    };
  }, [posKey, reportStart, getVolume]);

  useEffect(() => {
    const onFs = () => setFullscreen(document.fullscreenElement === shellRef.current);
    document.addEventListener('fullscreenchange', onFs);
    return () => document.removeEventListener('fullscreenchange', onFs);
  }, []);

  // Plein écran natif d'iOS (iPhone) : seule la vidéo est affichée, la VF en
  // surimpression HTML disparaît. On recopie alors la VF dans une piste texte
  // de la vidéo, qu'iOS affiche lui-même ; hors de ce mode la piste est coupée
  // (sinon la VF s'afficherait deux fois).
  const [nativeFs, setNativeFs] = useState(false);
  const nativeTrack = useRef<TextTrack | null>(null);
  const noSpoil = useNoSpoil();
  useEffect(() => {
    const v = videoRef.current;
    if (!v) return;
    const on = () => setNativeFs(true);
    const off = () => setNativeFs(false);
    v.addEventListener('webkitbeginfullscreen', on);
    v.addEventListener('webkitendfullscreen', off);
    return () => {
      v.removeEventListener('webkitbeginfullscreen', on);
      v.removeEventListener('webkitendfullscreen', off);
    };
  }, []);
  useEffect(() => {
    const v = videoRef.current;
    if (!v || !nativeFs || !vfOn || typeof VTTCue === 'undefined') return;
    // Une piste ajoutée par addTextTrack ne peut pas être retirée : on la réutilise.
    const track = (nativeTrack.current ??= v.addTextTrack('subtitles', 'Français', 'fr'));
    for (const c of Array.from(track.cues ?? [])) track.removeCue(c);
    subtitles.forEach((s, i) => {
      const start = s.video_ts + subDelay;
      const next = subtitles[i + 1];
      // Comme la surimpression : le temps de lire, sans trop chevaucher la ligne suivante.
      const nextStart = next ? next.video_ts + subDelay : Infinity;
      const end = Math.min(start + readDuration(s), Math.max(nextStart, start + minReadTime(s)));
      const cue = new VTTCue(Math.max(0, start), Math.max(start + 0.5, end), noSpoil ? stripScores(s.text) : s.text);
      if (subPos === 'haut') cue.line = 0;
      track.addCue(cue);
    });
    track.mode = 'showing';
    return () => {
      track.mode = 'disabled';
    };
  }, [nativeFs, vfOn, subtitles, subDelay, subPos, noSpoil]);

  // --- actions
  const play = useCallback(
    (from?: number) => {
      const v = videoRef.current;
      if (!v) return;
      // Appli TV : lecture par le lecteur natif (le WebView des TV affiche mal la vidéo).
      if (tv && src && kind && hasNativePlayer()) {
        const ok = playNative(
          {
            url: new URL(src, location.href).toString(),
            kind,
            position: from ?? 0,
            vtt: vfOn ? toWebVtt(subtitles, subDelay, subPos, noSpoil) : '',
            subScale: SUB_SCALE[subSize],
            // VF doublée choisie et disponible : le lecteur natif lit le manifeste (adresse absolue).
            ...(dubOn && dub.available && matchId !== undefined ? { dub: `${location.origin}/api/matches/${matchId}/dub` } : {}),
          },
          (position, ended) => {
            if (!posKey) return;
            if (ended) {
              writePref(posKey, null);
              setResumeAt(null);
            } else if (position > 30) {
              writePref(posKey, String(Math.floor(position)));
              setResumeAt(position);
            }
          },
        );
        if (ok) return;
      }
      warmUp();
      unlockDub(); // geste : le contexte audio de la VF doublée peut démarrer
      if (!startRef.current.sent && !startRef.current.at) startRef.current.at = performance.now();
      setStarted(true);
      if (from !== undefined) playback.seek(from);
      void v.play().catch(() => undefined);
    },
    [playback, warmUp, unlockDub, tv, src, kind, vfOn, subtitles, subDelay, subPos, noSpoil, subSize, posKey, dubOn, dub.available, matchId],
  );

  const togglePlay = useCallback(() => {
    const v = videoRef.current;
    if (!v) return;
    if (v.paused) play();
    else v.pause();
  }, [play]);

  const skip = useCallback(
    (delta: number) => {
      warmUp();
      playback.seek(playback.currentTime + delta);
    },
    [playback, warmUp],
  );

  const toggleFullscreen = useCallback(() => {
    const shell = shellRef.current;
    const v = videoRef.current as (HTMLVideoElement & { webkitEnterFullscreen?: () => void }) | null;
    if (!shell) return;
    // TV : plein écran CSS (voir fsRef), jamais la Fullscreen API.
    if (tv) {
      setFullscreen((f) => !f);
      return;
    }
    if (document.fullscreenElement) void document.exitFullscreen().catch(() => undefined);
    else if (shell.requestFullscreen) void shell.requestFullscreen().catch(() => undefined);
    else v?.webkitEnterFullscreen?.(); // iPhone : plein écran natif, VF recopiée dans une piste texte (voir plus haut)
  }, [tv]);

  const toggleMute = useCallback(() => {
    const v = videoRef.current;
    if (v) v.muted = !v.muted;
  }, []);

  const toggleVf = useCallback(() => {
    setVfOn((on) => {
      writePref('bl:vf', on ? '0' : '1');
      return !on;
    });
  }, []);

  const chooseQuality = useCallback((q: Quality) => {
    setQuality(q);
    writePref('bl:quality', String(q));
    const m = mp4Ref.current;
    if (m) {
      switchMp4(q === 'auto' ? null : (mp4ForHeight(m.list, q)?.name ?? null));
      return;
    }
    const hls = hlsRef.current;
    if (!hls) return;
    // `nextLevel` bascule au prochain segment : pas de vidage brutal du tampon.
    hls.nextLevel = q === 'auto' ? -1 : levelForHeight(hls.levels, q);
  }, [switchMp4]);

  const chooseSize = useCallback((s: SubSize) => {
    setSubSize(s);
    writePref('bl:subsize', s);
  }, []);

  const choosePos = useCallback((p: SubPos) => {
    setSubPos(p);
    writePref('bl:subpos', p);
  }, []);

  const chooseVoiceColors = useCallback((on: boolean) => {
    setVoiceColors(on);
    writePref('bl:voices', on ? '1' : '0');
  }, []);

  const chooseDelay = useCallback((d: number) => {
    const v = Math.round(Math.max(-5, Math.min(10, d)) * 10) / 10;
    setSubDelay(v);
    writePref('bl:subdelay', String(v));
  }, []);

  const chooseDub = useCallback(
    (on: boolean) => {
      if (on) unlockDub(true); // dans le clic : le navigateur autorise le son Web Audio
      setDubOn(on);
      writePref('bl:dub', on ? '1' : '0');
    },
    [unlockDub],
  );

  // Réécouter une phrase dans l'une ou l'autre langue. Le geste de
  // l'administrateur autorise le son, sans enregistrer le choix pour les autres matchs.
  useEffect(() => playback.onReviewVoice((on) => {
    if (on) unlockDub(true);
    setDubOn(on);
  }), [playback, unlockDub]);

  const chooseSpeed = useCallback((s: number) => {
    setSpeed(s);
    if (videoRef.current) videoRef.current.playbackRate = s;
  }, []);

  // --- masquage automatique des contrôles pendant la lecture
  const hideTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const poke = useCallback(() => {
    setControlsShown(true);
    clearTimeout(hideTimer.current);
    hideTimer.current = setTimeout(() => {
      const v = videoRef.current;
      if (!v || v.paused) return;
      // TV : le focus ne reste pas sur un bouton devenu invisible.
      const shell = shellRef.current;
      const a = document.activeElement;
      if (shell && a !== shell && a?.closest('.player-controls') && shell.contains(a) && isTvApp()) {
        if (!document.querySelector('.player [role="dialog"]')) shell.focus({ preventScroll: true });
        else return;
      }
      setControlsShown(false);
    }, 2800);
  }, []);
  useEffect(() => {
    if (paused) {
      clearTimeout(hideTimer.current);
      setControlsShown(true);
    } else poke();
  }, [paused, poke]);
  useEffect(() => () => clearTimeout(hideTimer.current), []);

  // --- télécommande (appli TV). Cadre du lecteur focalisé : OK lecture/pause,
  // ←/→ ±10 s (appui long : 30 s puis 60 s), ↑/↓ barre de contrôle. Sur un
  // bouton de la barre, la navigation à la croix (spatialNav) reprend la main.
  const repeats = useRef(0);
  useEffect(() => {
    if (!tv) return;
    const onKey = (e: KeyboardEvent) => {
      const shell = shellRef.current;
      if (!shell || e.defaultPrevented || document.activeElement !== shell) return;
      switch (e.key) {
        case 'Enter':
        case ' ':
          togglePlay();
          break;
        case 'ArrowLeft':
        case 'ArrowRight': {
          repeats.current = e.repeat ? repeats.current + 1 : 0;
          const step = repeats.current < 6 ? 10 : repeats.current < 16 ? 30 : 60;
          skip(e.key === 'ArrowLeft' ? -step : step);
          break;
        }
        case 'ArrowUp':
        case 'ArrowDown': {
          // Hors plein écran : ↑/↓ quittent le lecteur (statistiques, liens de la page).
          if (!fsRef.current) {
            e.preventDefault();
            moveFocus(e.key === 'ArrowUp' ? 'up' : 'down');
            return;
          }
          setControlsShown(true);
          const first = shell.querySelector<HTMLElement>('.player-controls button');
          if (first) requestAnimationFrame(() => first.focus({ preventScroll: true }));
          break;
        }
        default:
          return;
      }
      e.preventDefault();
      poke();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [tv, togglePlay, skip, poke]);

  // TV : la lecture démarre en plein écran, le cadre prend le focus.
  useEffect(() => {
    if (!tv || !started) return;
    const shell = shellRef.current;
    if (!shell) return;
    shell.focus({ preventScroll: true });
    setFullscreen(true);
  }, [tv, started]);

  // TV : plein écran en CSS (cadre fixe sur tout l'écran) plutôt que la Fullscreen API.
  // Dans l'appli, la Fullscreen API fait sortir la vidéo du WebView (vue plein écran
  // native) : sur les TV, son sans image et télécommande perdue. Ici tout reste dans
  // la page ; la page dessous ne défile plus.
  useEffect(() => {
    fsRef.current = fullscreen;
    if (!tv || !fullscreen) return;
    const html = document.documentElement;
    const prev = html.style.overflow;
    html.style.overflow = 'hidden';
    return () => {
      html.style.overflow = prev;
    };
  }, [tv, fullscreen]);

  // TV : menu ouvert → focus sur sa première option.
  useEffect(() => {
    if (!tv || !menuOpen) return;
    const id = requestAnimationFrame(() =>
      shellRef.current?.querySelector<HTMLElement>('[role="dialog"] button')?.focus({ preventScroll: true }),
    );
    return () => cancelAnimationFrame(id);
  }, [tv, menuOpen]);

  // --- raccourcis clavier (ordinateur)
  useEffect(() => {
    if (tv) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey) return;
      const t = e.target as HTMLElement | null;
      if (t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))) return;
      const inPlayer = !!t && !!shellRef.current?.contains(t);
      // Raccourcis actifs seulement quand le lecteur a le focus (ou en plein
      // écran) : ailleurs, espace et flèches servent à la page (défilement, onglets).
      if (!inPlayer && !document.fullscreenElement) return;
      const onControl = !!t && /^(BUTTON|A)$/.test(t.tagName);
      switch (e.key) {
        case ' ':
        case 'k':
        case 'K':
          if (onControl && e.key === ' ') return; // laisse le bouton s'activer
          e.preventDefault();
          togglePlay();
          break;
        case 'ArrowLeft':
        case 'j':
        case 'J':
          if (t?.getAttribute('role') === 'slider') return;
          e.preventDefault();
          skip(-10);
          break;
        case 'ArrowRight':
        case 'l':
        case 'L':
          if (t?.getAttribute('role') === 'slider') return;
          e.preventDefault();
          skip(10);
          break;
        case 'f':
        case 'F':
          e.preventDefault();
          toggleFullscreen();
          break;
        case 'm':
        case 'M':
          toggleMute();
          break;
        case 'c':
        case 'C':
          toggleVf();
          break;
        case 'Escape':
          if (inPlayer) setMenuOpen(false);
          return;
        default:
          return;
      }
      poke();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [tv, togglePlay, skip, toggleFullscreen, toggleMute, toggleVf, poke]);

  // --- application Android : télécommande, notification, Alexa, touche Retour (src/lib/appBridge.ts)
  const mediaTitle = useMemo(() => {
    const a = teamInfo(awayAbbr);
    const h = teamInfo(homeAbbr);
    return `${a.nick} @ ${h.nick}`;
  }, [awayAbbr, homeAbbr]);

  useEffect(() => {
    if (!isApp()) return;
    const off = onMediaAction((action, arg) => {
      const v = videoRef.current;
      if (!v) return;
      switch (action) {
        case 'playpause':
          togglePlay();
          break;
        case 'play':
          if (v.paused) togglePlay();
          break;
        case 'pause':
          if (!v.paused) v.pause();
          break;
        case 'forward':
          skip(10);
          break;
        case 'rewind':
          skip(-10);
          break;
        case 'next':
          skip(30);
          break;
        case 'previous':
          skip(-30);
          break;
        case 'seekto':
          if (arg !== null && Number.isFinite(arg)) playback.seek(arg);
          break;
        case 'menu':
          setMenuOpen((open) => !open);
          break;
      }
      poke();
    });
    return off;
  }, [togglePlay, skip, playback, poke]);

  useEffect(() => {
    if (!isApp()) return;
    const v = videoRef.current;
    if (!v) return;
    const send = () =>
      reportMediaState({
        playing: !v.paused,
        title: mediaTitle,
        subtitle: 'Replay · BasketLand',
        position: v.currentTime || 0,
        duration: Number.isFinite(v.duration) ? v.duration : (durationHint ?? 0),
      });
    const events = ['play', 'pause', 'seeked', 'loadedmetadata', 'ended'] as const;
    events.forEach((e) => v.addEventListener(e, send));
    const timer = setInterval(() => {
      if (!v.paused) send();
    }, 5000);
    return () => {
      events.forEach((e) => v.removeEventListener(e, send));
      clearInterval(timer);
    };
  }, [mediaTitle, durationHint]);

  // Touche Retour : menu fermé, puis (TV) barre quittée, puis plein écran quitté.
  useEffect(
    () =>
      onBack(() => {
        const shell = shellRef.current;
        if (menuOpen) {
          setMenuOpen(false);
          if (tv) shell?.querySelector<HTMLElement>('[data-menu-toggle] button')?.focus({ preventScroll: true });
          return true;
        }
        if (!shell || !tv) return false;
        const a = document.activeElement;
        if (a && a !== shell && shell.contains(a)) {
          shell.focus({ preventScroll: true });
          setControlsShown(false);
          return true;
        }
        if (fsRef.current) {
          setFullscreen(false);
          shell.focus({ preventScroll: true });
          return true;
        }
        return false;
      }),
    [menuOpen, tv],
  );

  const closeMenu = useCallback(() => setMenuOpen(false), []);

  const retry = useCallback(() => {
    setError(null);
    setReloadKey((k) => k + 1);
  }, []);

  const showControls = controlsShown || paused || menuOpen;
  const qualityLabel = formatQualityLabel(quality, activeHeight);

  return (
    <div
      ref={shellRef}
      className={`player group/player isolate overflow-hidden bg-black ${
        tv && fullscreen ? 'fixed inset-0 z-[2147483000] h-full w-full' : 'relative aspect-video w-full sm:rounded-2xl'
      } ${fullscreen ? '' : 'shadow-card ring-1 ring-ink-700/80'} ${showControls ? '' : 'cursor-none'} ${tv ? '' : 'focus:outline-none'}`}
      style={{ '--sub-scale': SUB_SCALE[subSize] } as React.CSSProperties}
      onPointerMove={poke}
      onPointerEnter={warmUp}
      onFocusCapture={warmUp}
      // PC : -1 = un clic sur l'image donne le focus au cadre (raccourcis clavier) sans l'ajouter à la tabulation.
      tabIndex={tv ? (started ? 0 : undefined) : -1}
      data-nav={tv ? 'manual' : undefined}
      data-fs={tv && fullscreen ? '' : undefined}
      aria-label={tv ? 'Lecteur : OK lecture ou pause, gauche et droite pour reculer ou avancer' : undefined}
    >
      {/* eslint-disable-next-line jsx-a11y/media-has-caption */}
      <video
        ref={videoRef}
        className="absolute inset-0 h-full w-full"
        // TV : un filtre (sans effet visible) garde la vidéo dans le rendu de la page ;
        // sans lui, barre masquée, le WebView la confie à une couche matérielle que
        // certaines TV n'affichent pas (son sans image).
        style={tv ? { filter: 'contrast(1.001)' } : undefined}
        playsInline
        preload="none"
        onClick={togglePlay}
        onDoubleClick={toggleFullscreen}
        aria-label="Replay du match"
      />
      {tv && started && showControls && <TvDiag videoRef={videoRef} hlsRef={hlsRef} />}

      {/* Plein écran : sans rien par-dessus la vidéo (barre masquée), Chrome confie la
          vidéo à la carte graphique (« overlay » matériel) et, sur certains PC, ce qui
          est dessiné au-dessus — la VF — disparaît. Un voile plein cadre quasi
          transparent garde la vidéo dans le rendu normal de la page. */}
      {((fullscreen && vfOn) || tv) && started && (
        <div className="pointer-events-none absolute inset-0" style={{ background: 'rgba(0,0,0,0.01)' }} aria-hidden="true" />
      )}

      {vfOn && started && (
        <SubtitleOverlay subs={subtitles} lifted={showControls} pos={subPos} voices={voiceColors ? voices : 0} />
      )}

      {/* Affiche avant la première lecture */}
      {!started && !error && (
        <Poster
          awayAbbr={awayAbbr}
          homeAbbr={homeAbbr}
          duration={durationHint ?? null}
          cues={subtitles.length}
          resumeAt={resumeAt}
          onPlay={play}
        />
      )}

      {started && waiting && !error && !paused && (
        <div className="pointer-events-none absolute inset-0 grid place-items-center" aria-hidden="true">
          <span className="h-14 w-14 animate-spin rounded-full border-[3px] border-white/15 border-t-flame" />
        </div>
      )}

      {started && paused && !waiting && !error && !ended && (
        <button
          type="button"
          onClick={() => play()}
          className="absolute left-1/2 top-1/2 grid h-16 w-16 -translate-x-1/2 -translate-y-1/2 place-items-center rounded-full bg-black/55 text-white backdrop-blur transition hover:scale-105 hover:bg-flame focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-flame"
          aria-label="Reprendre la lecture"
        >
          <Icon name="play" size={28} />
        </button>
      )}

      {ended && !error && (
        <div className="absolute inset-0 grid place-items-center bg-black/60 text-center">
          <div>
            <p className="font-display text-2xl font-bold uppercase tracking-wide">Fin du replay</p>
            <button type="button" className="btn-primary mt-4" onClick={() => play(0)}>
              <Icon name="replay" size={16} /> Revoir depuis le début
            </button>
          </div>
        </div>
      )}

      {error && <ErrorState message={error} onRetry={retry} />}

      {/* Barre de contrôles */}
      {started && (
        <div
          className={`player-controls absolute inset-x-0 bottom-0 z-10 px-3 pb-2 pt-10 transition-opacity duration-300 sm:px-4 sm:pb-3 ${
            showControls ? 'opacity-100' : 'pointer-events-none opacity-0'
          }`}
        >
          <Scrubber markers={markers} onSeekStart={warmUp} />
          <div className="mt-1.5 flex items-center gap-0.5 sm:gap-1.5">
            <CtrlButton label={paused ? 'Lecture (espace)' : 'Pause (espace)'} onClick={togglePlay}>
              <Icon name={paused ? 'play' : 'pause'} size={22} />
            </CtrlButton>
            <CtrlButton label="Reculer de 10 s (←)" onClick={() => skip(-10)}>
              <Icon name="back10" size={22} />
            </CtrlButton>
            <CtrlButton label="Avancer de 10 s (→)" onClick={() => skip(10)}>
              <Icon name="fwd10" size={22} />
            </CtrlButton>
            <div className="group/vol flex items-center">
              <CtrlButton label={muted ? 'Activer le son (M)' : 'Couper le son (M)'} onClick={toggleMute}>
                <Icon name={muted || volume === 0 ? 'mute' : 'volume'} size={20} />
              </CtrlButton>
              <input
                type="range"
                min={0}
                max={1}
                step={0.05}
                value={muted ? 0 : volume}
                onChange={(e) => {
                  const v = videoRef.current;
                  if (!v) return;
                  const level = Number(e.target.value);
                  changeVolume(level);
                  setVolume(getVolume());
                  v.muted = level === 0;
                }}
                className="player-volume hidden w-0 opacity-0 transition-all duration-200 group-hover/vol:w-20 group-hover/vol:opacity-100 focus-visible:w-20 focus-visible:opacity-100 sm:block"
                aria-label="Volume"
              />
            </div>
            <TimeText />
            <div className="ml-auto flex items-center gap-0.5 sm:gap-1">
              {dub.available && <DubButton on={dubOn} active={dub.active} hint={dub.hint} onClick={() => chooseDub(!dubOn)} />}
              <CtrlButton label={vfOn ? 'Masquer la VF (C)' : 'Afficher la VF (C)'} onClick={toggleVf} pressed={vfOn}>
                <span
                  className={`rounded-[5px] border-2 px-1 font-display text-[13px] font-bold leading-[14px] ${
                    vfOn ? 'border-flame bg-flame text-ink-950' : 'border-current'
                  }`}
                >
                  VF
                </span>
              </CtrlButton>
              <div data-menu-toggle>
                <CtrlButton label="Réglages" onClick={() => setMenuOpen((o) => !o)} pressed={menuOpen}>
                  <Icon name="gear" size={20} />
                </CtrlButton>
              </div>
              <CtrlButton label={fullscreen ? 'Quitter le plein écran (F)' : 'Plein écran (F)'} onClick={toggleFullscreen}>
                <Icon name={fullscreen ? 'shrink' : 'expand'} size={20} />
              </CtrlButton>
            </div>
          </div>
        </div>
      )}

      {menuOpen && started && (
        <SettingsMenu
          levels={levels}
          quality={quality}
          qualityLabel={qualityLabel}
          onQuality={chooseQuality}
          subSize={subSize}
          onSubSize={chooseSize}
          subPos={subPos}
          onSubPos={choosePos}
          voices={voices}
          voiceColors={voiceColors}
          onVoiceColors={chooseVoiceColors}
          subDelay={subDelay}
          onSubDelay={chooseDelay}
          speed={speed}
          onSpeed={chooseSpeed}
          dub={dub}
          dubOn={dubOn}
          onDub={chooseDub}
          roomLevel={roomLevel}
          onRoomLevel={(level) => {
            setRoomLevel(level);
            writePref('bl:room', String(level));
          }}
          onClose={closeMenu}
        />
      )}

    </div>
  );
}

// ---------------------------------------------------------------- sous-composants

/**
 * VF écrite sur l'image : la ligne en cours, compacte, sur un fond léger,
 * pour masquer le moins possible de l'image. Elle entre par un léger fondu.
 * Si les commentateurs enchaînent trop vite, la ligne précédente reste un
 * instant au-dessus, plus petite et estompée, le temps de finir de la lire.
 * Les moments forts (voix qui monte, cri) ressortent : texte plus appuyé,
 * liseré orange, et pour les plus forts une ligne plus grande qui « claque ».
 * Chaque commentateur a sa couleur de texte (jaune, cyan, vert…), comme le
 * sous-titrage télé, dès que deux voix au moins sont reconnues (`voices`).
 * Seul composant re-rendu au changement de ligne.
 */
const SubtitleOverlay = memo(function SubtitleOverlay({
  subs,
  lifted,
  pos,
  voices,
}: {
  subs: Subtitle[];
  lifted: boolean;
  pos: SubPos;
  voices: number;
}) {
  const lines = useScreenLines();
  const noSpoil = useNoSpoil();
  if (!lines.length) return null;
  const last = lines[lines.length - 1];
  const where = pos === 'haut' ? 'top-[5%]' : lifted ? 'bottom-[84px] sm:bottom-[96px]' : 'bottom-[5%]';
  return (
    <div
      className={`pointer-events-none absolute inset-x-0 z-[5] flex flex-col items-center gap-1 px-[6%] transition-[bottom] duration-300 ${where}`}
      aria-live="polite"
    >
      {lines.map((i) => {
        const s = subs[i];
        if (!s) return null;
        const current = i === last;
        const text = noSpoil ? stripScores(s.text) : s.text;
        const banner = s.kind === 'score' || s.kind === 'banniere';
        const emph = current && s.emphasis ? ` subtitle-emph-${Math.min(2, s.emphasis)}` : '';
        // Clé = n° de ligne : la ligne qui passe en retrait n'est pas recréée (pas de nouvelle animation).
        return (
          <div
            key={s.seq}
            className={`subtitle-box ${current ? 'subtitle-roll' : 'subtitle-prev'}${banner ? ' subtitle-banner' : ''}${emph}${voiceClass(s.voice, voices)}`}
            aria-hidden={current ? undefined : true}
          >
            <span className="subtitle-overlay subtitle-text">{text}</span>
          </div>
        );
      })}
    </div>
  );
});

/** Chrono « 12:34 / 2:15:07 », écrit directement dans le DOM. */
function TimeText() {
  const playback = usePlayback();
  const ref = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    let last = '';
    return playback.onTick((t, v) => {
      const txt = `${fmtTime(t)} / ${fmtTime(v.duration)}`;
      if (txt !== last && ref.current) {
        ref.current.textContent = txt;
        last = txt;
      }
    });
  }, [playback]);
  return <span ref={ref} className="num ml-1 whitespace-nowrap text-[15px] text-white/85 sm:text-base" aria-hidden="true" />;
}

/** Barre de progression : tampon, repères de quart, aperçu au survol, glisser. */
const Scrubber = memo(function Scrubber({ markers, onSeekStart }: { markers: Marker[]; onSeekStart: () => void }) {
  const playback = usePlayback();
  const trackRef = useRef<HTMLDivElement>(null);
  const playedRef = useRef<HTMLDivElement>(null);
  const bufferRef = useRef<HTMLDivElement>(null);
  const thumbRef = useRef<HTMLDivElement>(null);
  const hoverRef = useRef<HTMLDivElement>(null);
  const dragging = useRef(false);
  const [duration, setDuration] = useState(0);
  const durationRef = useRef(0);

  const paint = useCallback((frac: number) => {
    const f = Math.max(0, Math.min(1, frac));
    if (playedRef.current) playedRef.current.style.transform = `scaleX(${f})`;
    if (thumbRef.current) thumbRef.current.style.left = `${f * 100}%`;
  }, []);

  useEffect(() => {
    let lastValue = -1;
    const off = playback.onTick((t, v) => {
      const d = v.duration;
      if (Number.isFinite(d) && d > 0) {
        if (!dragging.current) paint(t / d);
        if (Math.abs(durationRef.current - d) > 1) {
          durationRef.current = d;
          setDuration(d);
        }
        const sec = Math.floor(t);
        if (sec !== lastValue && trackRef.current) {
          lastValue = sec;
          trackRef.current.setAttribute('aria-valuenow', String(sec));
          trackRef.current.setAttribute('aria-valuetext', fmtTime(t));
        }
      }
    });
    const v = playback.element;
    const onProgress = () => {
      if (!v || !bufferRef.current || !Number.isFinite(v.duration)) return;
      let end = 0;
      for (let i = 0; i < v.buffered.length; i++) {
        if (v.buffered.start(i) <= v.currentTime + 0.5) end = Math.max(end, v.buffered.end(i));
      }
      bufferRef.current.style.transform = `scaleX(${Math.min(1, end / v.duration)})`;
    };
    v?.addEventListener('progress', onProgress);
    v?.addEventListener('seeked', onProgress);
    return () => {
      off();
      v?.removeEventListener('progress', onProgress);
      v?.removeEventListener('seeked', onProgress);
    };
  }, [playback, paint]);

  const fracAt = (clientX: number) => {
    const r = trackRef.current?.getBoundingClientRect();
    if (!r || r.width === 0) return 0;
    return Math.max(0, Math.min(1, (clientX - r.left) / r.width));
  };

  const onPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!duration) return;
    onSeekStart();
    dragging.current = true;
    e.currentTarget.setPointerCapture(e.pointerId);
    paint(fracAt(e.clientX));
  };
  const onPointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const f = fracAt(e.clientX);
    if (hoverRef.current && duration) {
      hoverRef.current.style.left = `${f * 100}%`;
      hoverRef.current.textContent = fmtTime(f * duration);
    }
    if (dragging.current) paint(f);
  };
  const onPointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!dragging.current) return;
    dragging.current = false;
    playback.seek(fracAt(e.clientX) * duration);
  };
  const onKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const step = e.shiftKey ? 30 : 5;
    if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') playback.seek(playback.currentTime - step);
    else if (e.key === 'ArrowRight' || e.key === 'ArrowUp') playback.seek(playback.currentTime + step);
    else if (e.key === 'Home') playback.seek(0);
    else if (e.key === 'End') playback.seek(duration);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };

  return (
    <div
      ref={trackRef}
      role="slider"
      tabIndex={0}
      aria-label="Position dans le replay"
      aria-valuemin={0}
      aria-valuemax={Math.floor(duration)}
      className="scrubber group/scrub relative h-5 cursor-pointer touch-none select-none rounded focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-flame/70"
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={() => (dragging.current = false)}
      onKeyDown={onKeyDown}
    >
      <div className="absolute inset-x-0 top-1/2 h-[4px] -translate-y-1/2 overflow-hidden rounded-full bg-white/20 transition-[height] group-hover/scrub:h-[6px]">
        <div ref={bufferRef} className="absolute inset-0 origin-left scale-x-0 bg-white/30" />
        <div ref={playedRef} className="absolute inset-0 origin-left scale-x-0 bg-flame" />
      </div>
      {duration > 0 &&
        markers.map((m) => (
          <span
            key={m.label}
            className="pointer-events-none absolute top-1/2 h-2.5 w-[2px] -translate-y-1/2 rounded bg-white/70"
            style={{ left: `${(m.t / duration) * 100}%` }}
            title={m.label}
          >
            <span className="absolute -top-4 left-1/2 hidden -translate-x-1/2 font-display text-[10px] font-semibold uppercase tracking-wider text-white/70 group-hover/scrub:block">
              {m.label}
            </span>
          </span>
        ))}
      <div
        ref={thumbRef}
        className="pointer-events-none absolute top-1/2 h-3.5 w-3.5 -translate-x-1/2 -translate-y-1/2 scale-0 rounded-full bg-flame transition-transform group-hover/scrub:scale-100 group-focus-visible/scrub:scale-100"
      />
      <div
        ref={hoverRef}
        className="num pointer-events-none absolute -top-7 hidden -translate-x-1/2 rounded bg-black/80 px-1.5 py-0.5 text-xs text-white group-hover/scrub:block"
      />
    </div>
  );
});

const ROOM_LEVELS = [0.15, DUCK_LEVEL, 0.5];

function SettingsMenu({
  levels,
  quality,
  qualityLabel,
  onQuality,
  subSize,
  onSubSize,
  subPos,
  onSubPos,
  voices,
  voiceColors,
  onVoiceColors,
  subDelay,
  onSubDelay,
  speed,
  onSpeed,
  dub,
  dubOn,
  onDub,
  roomLevel,
  onRoomLevel,
  onClose,
}: {
  levels: LevelOption[];
  quality: Quality;
  qualityLabel: string;
  onQuality: (q: Quality) => void;
  subSize: SubSize;
  onSubSize: (s: SubSize) => void;
  subPos: SubPos;
  onSubPos: (p: SubPos) => void;
  voices: number;
  voiceColors: boolean;
  onVoiceColors: (on: boolean) => void;
  subDelay: number;
  onSubDelay: (d: number) => void;
  speed: number;
  onSpeed: (s: number) => void;
  dub: DubState;
  dubOn: boolean;
  onDub: (on: boolean) => void;
  roomLevel: number;
  onRoomLevel: (level: number) => void;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const onDown = (e: PointerEvent) => {
      const target = e.target as HTMLElement;
      if (!ref.current?.contains(target) && !target.closest?.('[data-menu-toggle]')) onClose();
    };
    document.addEventListener('pointerdown', onDown);
    return () => document.removeEventListener('pointerdown', onDown);
  }, [onClose]);
  return (
    <div
      ref={ref}
      role="dialog"
      aria-label="Réglages du lecteur"
      className="absolute bottom-[58px] right-2 z-20 max-h-[calc(100%-66px)] w-[248px] max-w-[80vw] overflow-y-auto overscroll-contain rounded-xl border border-white/10 bg-ink-900/95 p-3 text-sm shadow-card backdrop-blur-xl sm:bottom-[68px] sm:right-4 sm:max-h-[calc(100%-80px)]"
    >
      {dub.available && (
        <MenuGroup title="Voix" hint={dub.hint ?? undefined}>
          <Seg active={!dubOn} onClick={() => onDub(false)}>
            Originale (VO)
          </Seg>
          <Seg active={dubOn} onClick={() => onDub(true)}>
            VF doublée
          </Seg>
        </MenuGroup>
      )}
      {dub.available && dubOn && (
        <MenuGroup title="Son de la salle" hint="VO incluse">
          {ROOM_LEVELS.map((level) => (
            <Seg key={level} active={roomLevel === level} onClick={() => onRoomLevel(level)}>
              {Math.round(level * 100)} %
            </Seg>
          ))}
        </MenuGroup>
      )}
      {levels.length > 0 && (
        <MenuGroup title="Qualité" hint={qualityLabel}>
          <Seg active={quality === 'auto'} onClick={() => onQuality('auto')}>
            Auto
          </Seg>
          {levels.map((l) => (
            <Seg key={l.height} active={quality === l.height} onClick={() => onQuality(l.height)}>
              {l.label}
              {l.height >= 720 && <sup className="ml-0.5 text-[8px] text-flame-hot">HD</sup>}
            </Seg>
          ))}
        </MenuGroup>
      )}
      <MenuGroup title="Taille de la VF">
        {(['S', 'M', 'L', 'XL'] as SubSize[]).map((s) => (
          <Seg key={s} active={subSize === s} onClick={() => onSubSize(s)}>
            {s}
          </Seg>
        ))}
      </MenuGroup>
      <MenuGroup title="Position de la VF">
        <Seg active={subPos === 'bas'} onClick={() => onSubPos('bas')}>
          En bas
        </Seg>
        <Seg active={subPos === 'haut'} onClick={() => onSubPos('haut')}>
          En haut
        </Seg>
      </MenuGroup>
      {voices >= 2 && (
        <MenuGroup title="Couleur par commentateur" hint={`${voices} voix`}>
          <Seg active={voiceColors} onClick={() => onVoiceColors(true)}>
            Oui
          </Seg>
          <Seg active={!voiceColors} onClick={() => onVoiceColors(false)}>
            Non
          </Seg>
        </MenuGroup>
      )}
      <MenuGroup title="Synchro de la VF" hint={subDelay === 0 ? 'calée' : `${subDelay > 0 ? '+' : ''}${String(subDelay).replace('.', ',')} s`}>
        <Seg active={false} onClick={() => onSubDelay(subDelay - 0.5)}>
          Plus tôt
        </Seg>
        <Seg active={false} onClick={() => onSubDelay(subDelay + 0.5)}>
          Plus tard
        </Seg>
        <Seg active={subDelay === DEFAULT_SUB_DELAY} onClick={() => onSubDelay(DEFAULT_SUB_DELAY)}>
          Défaut
        </Seg>
      </MenuGroup>
      <MenuGroup title="Vitesse">
        {SPEEDS.map((s) => (
          <Seg key={s} active={speed === s} onClick={() => onSpeed(s)}>
            {s === 1 ? 'Normale' : `×${String(s).replace('.', ',')}`}
          </Seg>
        ))}
      </MenuGroup>
    </div>
  );
}

function MenuGroup({ title, hint, children }: { title: string; hint?: string; children: React.ReactNode }) {
  return (
    <div className="mb-3 last:mb-0">
      <div className="mb-1.5 flex items-baseline justify-between">
        <span className="kicker !text-[11px]">{title}</span>
        {hint && <span className="text-[11px] text-paper-faint">{hint}</span>}
      </div>
      <div className="flex flex-wrap gap-1">{children}</div>
    </div>
  );
}

function Seg({ active, onClick, children }: { active: boolean; onClick: () => void; children: React.ReactNode }) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-pressed={active}
      className={`rounded-md px-2.5 py-1 text-xs font-semibold transition focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-flame/60 ${
        active ? 'bg-flame text-ink-950' : 'bg-white/5 text-paper-dim hover:bg-white/10 hover:text-paper'
      }`}
    >
      {children}
    </button>
  );
}

/** Pastille « VF doublée » à côté du bouton VF, quand la voix française est choisie. */
/** Bouton de la barre : VF doublée (voix française) ou version originale, en un clic. */
function DubButton({ on, active, hint, onClick }: { on: boolean; active: boolean; hint: string | null; onClick: () => void }) {
  const state = !on
    ? 'version originale'
    : active
      ? 'VF doublée active'
      : hint?.startsWith('VF doublée')
        ? hint
        : `VF doublée : ${hint ?? 'version originale ici'}`;
  return (
    <button
      type="button"
      onClick={onClick}
      aria-pressed={on}
      aria-label={on ? 'Revenir à la version originale' : 'Écouter la VF doublée'}
      title={state}
      data-testid="dub-toggle"
      className={`${on && active ? 'chip-flame' : 'chip'} mr-1 inline-flex cursor-pointer items-center gap-1 whitespace-nowrap`}
    >
      <span className={`h-1.5 w-1.5 rounded-full ${on ? (active ? 'bg-flame' : 'bg-paper') : 'bg-paper-faint'}`} aria-hidden="true" />
      {on ? 'VF doublée' : 'VO'}
    </button>
  );
}

function CtrlButton({
  label,
  onClick,
  pressed,
  children,
}: {
  label: string;
  onClick: () => void;
  pressed?: boolean;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-label={label}
      aria-pressed={pressed}
      title={label}
      className="grid h-9 w-9 place-items-center rounded-full text-white/90 transition hover:bg-white/10 hover:text-white focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-flame/70 sm:h-10 sm:w-10"
    >
      {children}
    </button>
  );
}

function Poster({
  awayAbbr,
  homeAbbr,
  duration,
  cues,
  resumeAt,
  onPlay,
}: {
  awayAbbr: string;
  homeAbbr: string;
  duration: number | null;
  cues: number;
  resumeAt: number | null;
  onPlay: (from?: number) => void;
}) {
  const a = teamInfo(awayAbbr);
  const h = teamInfo(homeAbbr);
  return (
    <div
      className="poster absolute inset-0 z-10 flex flex-col items-center justify-center gap-4 px-4 text-center sm:gap-6"
      style={{ '--team-a-deep': a.primary, '--team-b-deep': h.primary } as React.CSSProperties}
    >
      <div className="flex items-center gap-4 sm:gap-8" aria-hidden="true">
        <TeamLogo abbr={awayAbbr} size={64} className="sm:hidden" />
        <TeamLogo abbr={awayAbbr} size={104} className="hidden sm:inline-flex" />
        <span className="font-display text-lg font-bold uppercase tracking-[0.2em] text-white/40 sm:text-2xl">vs</span>
        <TeamLogo abbr={homeAbbr} size={64} className="sm:hidden" />
        <TeamLogo abbr={homeAbbr} size={104} className="hidden sm:inline-flex" />
      </div>
      <div className="flex flex-wrap items-center justify-center gap-2">
        <button
          type="button"
          onClick={() => onPlay(resumeAt ? 0 : undefined)}
          className="btn-primary !px-5 !py-2.5 !text-[15px]"
          data-tv-autofocus={resumeAt ? undefined : ''}
        >
          <Icon name="play" size={18} />
          {resumeAt ? 'Depuis le début' : 'Lancer le replay'}
        </button>
        {resumeAt && (
          <button
            type="button"
            onClick={() => onPlay(resumeAt)}
            className="btn !px-5 !py-2.5 !text-[15px] !bg-black/40 backdrop-blur"
            data-tv-autofocus=""
          >
            <Icon name="replay" size={16} />
            Reprendre à {fmtTime(resumeAt)}
          </button>
        )}
      </div>
      <div className="flex flex-wrap items-center justify-center gap-x-3 gap-y-1 text-xs text-white/60">
        {duration ? <span className="num text-sm">{fmtTime(duration)}</span> : null}
        {cues > 0 && (
          <span className="inline-flex items-center gap-1.5">
            <span className="h-1.5 w-1.5 rounded-full bg-flame" /> Commentaires traduits en français · {cues} sous-titres
          </span>
        )}
        <span className="hidden sm:inline">Espace : lecture · ← → : ±10 s · F : plein écran · C : VF</span>
      </div>
    </div>
  );
}

function ErrorState({ message, onRetry }: { message: string; onRetry: () => void }) {
  return (
    <div className="absolute inset-0 z-20 grid place-items-center bg-ink-950/90 p-6 text-center backdrop-blur-sm" role="alert">
      <div className="max-w-md">
        <span className="mx-auto mb-3 grid h-12 w-12 place-items-center rounded-full bg-loss/15 text-loss">
          <Icon name="alert" size={24} />
        </span>
        <p className="font-display text-xl font-bold uppercase tracking-wide text-paper">Lecture impossible</p>
        <p className="mt-1.5 text-sm text-paper-dim">{message}</p>
        <button type="button" onClick={onRetry} className="btn-primary mt-4">
          <Icon name="replay" size={16} /> Réessayer
        </button>
      </div>
    </div>
  );
}

const PATHS: Record<string, React.ReactNode> = {
  play: <path d="M7 4.5v15a1 1 0 0 0 1.5.86l12.5-7.5a1 1 0 0 0 0-1.72L8.5 3.64A1 1 0 0 0 7 4.5Z" fill="currentColor" stroke="none" />,
  pause: (
    <>
      <rect x="6" y="4.5" width="4" height="15" rx="1" fill="currentColor" stroke="none" />
      <rect x="14" y="4.5" width="4" height="15" rx="1" fill="currentColor" stroke="none" />
    </>
  ),
  back10: (
    <>
      <path d="M4 12a8 8 0 1 0 2.4-5.7" />
      <path d="M4 4v4h4" />
      <text x="12" y="15.5" textAnchor="middle" fontSize="7.5" fontWeight="700" fill="currentColor" stroke="none">
        10
      </text>
    </>
  ),
  fwd10: (
    <>
      <path d="M20 12a8 8 0 1 1-2.4-5.7" />
      <path d="M20 4v4h-4" />
      <text x="12" y="15.5" textAnchor="middle" fontSize="7.5" fontWeight="700" fill="currentColor" stroke="none">
        10
      </text>
    </>
  ),
  volume: (
    <>
      <path d="M4 9.5h3.5L12 5v14l-4.5-4.5H4z" fill="currentColor" />
      <path d="M15.5 8.5a5 5 0 0 1 0 7M18.5 6a8.5 8.5 0 0 1 0 12" />
    </>
  ),
  mute: (
    <>
      <path d="M4 9.5h3.5L12 5v14l-4.5-4.5H4z" fill="currentColor" />
      <path d="M16 9.5l5 5M21 9.5l-5 5" />
    </>
  ),
  gear: (
    <>
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1Z" />
    </>
  ),
  expand: <path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" />,
  shrink: <path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5" />,
  replay: (
    <>
      <path d="M4 12a8 8 0 1 0 2.4-5.7" />
      <path d="M4 4v4h4" />
    </>
  ),
  alert: (
    <>
      <path d="M12 3 2 20h20L12 3Z" />
      <path d="M12 10v4M12 17h.01" />
    </>
  ),
};

function Icon({ name, size = 20 }: { name: string; size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      {PATHS[name]}
    </svg>
  );
}

/**
 * TV : diagnostic de l'image, affiché avec la barre de contrôle. `images` = images
 * décodées (perdues) ; `lum` = luminosité moyenne lue dans l'image décodée (0 = noir).
 * Images qui avancent + lum > 0 avec un écran noir : la TV décode mais n'affiche pas.
 */
function TvDiag({
  videoRef,
  hlsRef,
}: {
  videoRef: React.RefObject<HTMLVideoElement | null>;
  hlsRef: React.RefObject<HlsType | null>;
}) {
  const [text, setText] = useState('');
  useEffect(() => {
    const probe = document.createElement('canvas');
    probe.width = 16;
    probe.height = 9;
    const pctx = probe.getContext('2d', { willReadFrequently: true });
    const tick = () => {
      const v = videoRef.current;
      if (!v) return;
      const q = v.getVideoPlaybackQuality?.();
      let lum = '?';
      try {
        if (pctx && v.readyState >= 2) {
          pctx.drawImage(v, 0, 0, 16, 9);
          const d = pctx.getImageData(0, 0, 16, 9).data;
          let sum = 0;
          for (let i = 0; i < d.length; i += 4) sum += d[i] + d[i + 1] + d[i + 2];
          lum = String(Math.round(sum / (d.length / 4) / 3));
        }
      } catch (e) {
        lum = 'err ' + (e as Error).name;
      }
      const hls = hlsRef.current;
      const lvl = hls && hls.currentLevel >= 0 ? hls.levels[hls.currentLevel] : null;
      const chrome = /Chrome\/(\d+)/.exec(navigator.userAgent)?.[1] ?? '?';
      const model = /Android [\d.]+; ([^;)]+)/.exec(navigator.userAgent)?.[1] ?? '';
      setText(
        [
          `${v.videoWidth}x${v.videoHeight} rs${v.readyState}`,
          q ? `images ${q.totalVideoFrames} (perdues ${q.droppedVideoFrames})` : 'images ?',
          `lum ${lum}`,
          hls ? `hls ${lvl ? `${lvl.height}p ${lvl.videoCodec ?? ''}` : '?'}` : 'mp4',
          `Chrome ${chrome} ${model}`,
        ].join(' · '),
      );
    };
    tick();
    const id = setInterval(tick, 1000);
    return () => clearInterval(id);
  }, [videoRef, hlsRef]);
  return (
    <div className="pointer-events-none absolute left-2 top-2 z-30 rounded bg-black/75 px-2 py-1 font-mono text-[11px] text-white" aria-hidden="true">
      {text}
    </div>
  );
}
