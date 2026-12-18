'use client';

import { useState } from 'react';
import { useReloadPage } from '@/components/page/pageData';

/**
 * Administrateurs : le replay affiché n'est pas le bon match. « Dissocier »
 * retire la vidéo de ce match (elle ne lui sera plus proposée), efface ce
 * qui en dépendait (calage, traduction) et relance aussitôt la recherche
 * (`POST /api/matches/[id]/replay`, `{ action: 'dissociate' }`).
 */
export default function ReplayAdmin({ matchId }: { matchId: number }) {
  const reload = useReloadPage();
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  const dissociate = async () => {
    const ok = window.confirm(
      'Dissocier ce replay du match ?\n\nLa vidéo ne sera plus proposée pour ce match, le calage et la traduction des commentaires liés sont effacés, et une nouvelle recherche est lancée.',
    );
    if (!ok) return;
    setBusy(true);
    try {
      const r = await fetch(`/api/matches/${matchId}/replay`, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ action: 'dissociate' }),
      });
      const d = (await r.json().catch(() => ({}))) as { message?: string; error?: string };
      setMessage(d.message ?? d.error ?? null);
      if (r.ok) reload();
    } catch {
      setMessage('Action impossible : connexion au serveur perdue.');
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-paper-faint">
      <span>Mauvais match dans ce replay ?</span>
      <button type="button" onClick={() => void dissociate()} disabled={busy} className="btn !py-1 text-xs">
        {busy ? 'Dissociation…' : 'Dissocier et relancer la recherche'}
      </button>
      <span role="status" aria-live="polite">
        {message}
      </span>
    </div>
  );
}
