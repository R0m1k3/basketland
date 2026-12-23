import suggestions from './nbaReadings.json';

export { suggestions };

// Le son est proposé à l’administrateur. Une lecture existante, y compris
// avec une autre casse, reste prioritaire. Ne jamais couper la dernière ligne.
export function withSuggestions(list: string, choices = suggestions) {
  const normalize = (s: string) => s.trim().normalize('NFC').replace(/\s+/g, ' ').toLowerCase();
  const present = new Set(list.split('\n').map(line => normalize(line.split('=')[0])));
  const additions: string[] = [];
  for (const { name, reading } of choices) {
    const key = normalize(name);
    if (present.has(key)) continue;
    present.add(key);
    additions.push(`${name} = ${reading}`);
  }
  if (!additions.length) return { text: list, added: 0, tooLong: false };
  const text = list + (list && !list.endsWith('\n') ? '\n' : '') + additions.join('\n');
  if (text.length > 2000) return { text: list, added: 0, tooLong: true };
  return { text, added: additions.length, tooLong: false };
}
