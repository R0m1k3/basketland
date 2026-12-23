'use client';

import type { ComponentProps } from 'react';

// Retirer un élément audio du DOM ne suffit pas à interrompre la lecture.
function stopOnDetach(audio: HTMLAudioElement | null) {
  if (audio) return () => audio.pause();
}

export default function VoiceAudio(props: ComponentProps<'audio'>) {
  return <audio ref={stopOnDetach} {...props} />;
}
