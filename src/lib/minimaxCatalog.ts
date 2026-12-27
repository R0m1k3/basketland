/**
 * Catalogue MiniMax proposé dans la page Paramètres (sans dépendance serveur :
 * importé aussi par le formulaire côté navigateur).
 */

/** Modèles texte MiniMax proposés pour la traduction des commentaires (API compatible OpenAI). */
export const MINIMAX_TEXT_MODELS = [
  { id: 'MiniMax-M3.1-Flash', label: 'MiniMax M3.1 Flash — rapide' },
  { id: 'DeepSeek-Flash', label: 'DeepSeek Flash — rapide, compris dans le forfait MiniMax' },
  { id: 'MiniMax-M4', label: 'MiniMax M4 — le plus récent, plus lent' },
  { id: 'MiniMax-M3', label: 'MiniMax M3 — bientôt retiré par MiniMax' },
] as const;
export const MINIMAX_DEFAULT_TEXT_MODEL = 'MiniMax-M3.1-Flash';
/** Reprise des lignes douteuses : défaut (`DEFAULT_REPAIR_MODEL` côté serveur), et modèles proposés, sans M3 en fin de vie. */
export const MINIMAX_DEFAULT_REPAIR_MODEL = 'MiniMax-M4';
export const MINIMAX_REPAIR_MODELS = MINIMAX_TEXT_MODELS.filter((m) => m.id !== 'MiniMax-M3');
