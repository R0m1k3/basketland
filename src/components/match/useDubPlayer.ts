'use client';

import { useCallback, useEffect, useRef, useState, useSyncExternalStore, type RefObject } from 'react';
import { DUCK_LEVEL, DubPlayer, IDLE_DUB_STATE, type AudioContextLike, type DubState } from './dubPlayer';

export function createAudioContext(): AudioContextLike {
  const w = window as typeof window & { webkitAudioContext?: typeof AudioContext };
  const Ctor = w.AudioContext ?? w.webkitAudioContext;
  if (!Ctor) throw new Error('Web Audio indisponible');
  try {
    return new Ctor({ latencyHint: 'playback' }) as unknown as AudioContextLike;
  } catch (error) {
    // Certains anciens navigateurs ne prennent aucun argument.
    if (!(error instanceof TypeError)) throw error;
    return new Ctor() as unknown as AudioContextLike;
  }
}

const noSubscribe = () => () => undefined;
const idleSnapshot = () => IDLE_DUB_STATE;

export interface DubControls {
  state: DubState;
  getVolume: () => number;
  setVolume: (volume: number) => void;
  /**
   * À appeler DANS un gestionnaire de geste (clic sur lecture, choix « VF
   * doublée ») : les navigateurs n'autorisent le son Web Audio qu'ainsi.
   * Sans `force`, sans effet tant que la VF doublée n'est pas choisie.
   */
  unlock: (force?: boolean) => void;
}

/**
 * VF doublée du match, jouée par-dessus l'élément vidéo (voir dubPlayer.ts).
 * Le manifeste est interrogé même VF doublée non choisie (sans `?t=`, qui
 * n'accompagne que la lecture de la VF doublée), pour
 * savoir s'il faut proposer le choix dans le menu.
 */
export function useDubPlayer(videoRef: RefObject<HTMLVideoElement | null>, matchId: number | null, enabled: boolean, revision = 0, roomLevel = DUCK_LEVEL): DubControls {
  const [player, setPlayer] = useState<DubPlayer | null>(null);
  const playerRef = useRef<DubPlayer | null>(null);

  useEffect(() => {
    const video = videoRef.current;
    if (!video || matchId === null) return;
    const p = new DubPlayer({
      video,
      manifestUrl: `/api/matches/${matchId}/dub`,
      createAudioContext,
      fetch: (url, init) => fetch(url, init),
    });
    playerRef.current = p;
    setPlayer(p);
    return () => {
      p.destroy();
      if (playerRef.current === p) playerRef.current = null;
      setPlayer(null);
    };
  }, [videoRef, matchId]);

  useEffect(() => {
    player?.setRoomLevel(roomLevel);
  }, [player, roomLevel]);

  useEffect(() => {
    player?.setEnabled(enabled);
  }, [player, enabled]);

  useEffect(() => {
    if (revision) void player?.refresh();
  }, [player, revision]);

  const state = useSyncExternalStore(player ? player.subscribe : noSubscribe, player ? player.getSnapshot : idleSnapshot, idleSnapshot);
  const unlock = useCallback((force?: boolean) => playerRef.current?.unlock(force), []);
  const getVolume = useCallback(() => playerRef.current?.getVolume() ?? videoRef.current?.volume ?? 1, [videoRef]);
  const setVolume = useCallback((volume: number) => {
    if (playerRef.current) playerRef.current.setVolume(volume);
    else if (videoRef.current) videoRef.current.volume = volume;
  }, [videoRef]);
  return { state, unlock, getVolume, setVolume };
}
