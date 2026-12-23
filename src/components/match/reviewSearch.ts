/** Recherche locale dans les deux textes accessibles à l'administrateur.
 * Les indices renvoient toujours à la liste entière reçue du serveur. */
interface ReviewText {
  en: string;
  fr: string | null;
}

function words(value: string): string[] {
  return value
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .replace(/œ/g, 'oe')
    .match(/\p{L}+|[0-9]+/gu) ?? [];
}

export function reviewMatches(lines: ReviewText[], query: string, digitsOnly: boolean): number[] {
  const terms = words(query);
  const indices: number[] = [];
  lines.forEach((line, i) => {
    const text = `${line.en} ${line.fr ?? ''}`;
    if (digitsOnly && !/[0-9]/.test(text)) return;
    if (terms.length) {
      // « 104-99 » retrouve « 104 à 99 », sans confondre 4 et 104.
      const tokens = words(text);
      if (!terms.every((term) => /^[0-9]/.test(term)
        ? tokens.includes(term)
        : tokens.some((token) => token.includes(term)))) return;
    }
    indices.push(i);
  });
  return indices;
}
