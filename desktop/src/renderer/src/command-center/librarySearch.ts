// Finding a skill or a prompt, and reading one as a person sees it.
import type { LibraryEntry, LibraryKind } from '../../../shared/library';

/** The entries that hold every word, the ones named so first. */
export function searchLibrary(entries: LibraryEntry[], query: string): LibraryEntry[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return entries;
  const rank = (entry: LibraryEntry): number => {
    const id = entry.id.toLowerCase();
    if (id === words[0]) return 0;
    return id.startsWith(words[0]) ? 1 : words.every((word) => id.includes(word)) ? 2 : 3;
  };
  return entries
    .filter((entry) => words.every((word) => `${entry.id} ${entry.name} ${entry.description}`.toLowerCase().includes(word)))
    .sort((a, b) => rank(a) - rank(b));
}

/** What the text says, without the head agents read. */
export function withoutHead(text: string): string {
  const head = /^---\r?\n[\s\S]*?\n---\r?\n?/.exec(text);
  return (head ? text.slice(head[0].length) : text).trim();
}

/** What goes in the composer: a skill by its name, a prompt whole. */
export const asMessage = (kind: LibraryKind, id: string, text: string): string => (kind === 'skill' ? `/${skillName(text) || id} ` : withoutHead(text));

/** The name in the head of a skill, as the server reads it. */
function skillName(text: string): string {
  const head = /^---\r?\n([\s\S]*?)\n---/.exec(text)?.[1] ?? '';
  const name = /^name:\s*(.+)$/m.exec(head)?.[1] ?? '';
  return name.replace(/^["']|["']$/g, '').trim().toLowerCase().replace(/[^a-z0-9]/g, '-').replace(/^-+|-+$/g, '');
}

/** A file to start from by hand. */
export const blankText = (kind: LibraryKind): string =>
  kind === 'skill'
    ? '---\nname: my-skill\ndescription: What it does. Use it when…\n---\n\n# My skill\n\n1. First step.\n2. How to check the result.\n'
    : '# My prompt\n\nWrite {{what}} for {{whom}}.\n';

/** A name that can be a file: `video/launch teaser` stays, marks go. */
export const fileName = (typed: string): string =>
  typed.split('/').map((part) => part.replace(/[^\p{L}\p{N}\-_. ]/gu, '').replace(/^[.\s]+|\s+$/g, '')).filter(Boolean).join('/');
