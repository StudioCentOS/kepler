// Links between Brain notes: what someone wrote, and what was copied from another scope. A note that
// only names another is not linked to it: guessing drew thousands of lines nobody had written.
export type BrainScope = 'owner' | 'team' | 'project' | 'agent';

export interface BrainNote {
  id: string;
  scope: BrainScope;
  title: string;
  content: string;
  tags: string[];
  sourceEntryId?: string | null;
}

export type LinkKind = 'written' | 'promoted';

export interface BrainLink {
  from: string;
  to: string;
  kind: LinkKind;
}

export interface BrainHealth {
  orphans: string[];
  missing: number;
  duplicates: string[][];
}

const LINK = /\[\[([^\]|\n]*)(?:\|[^\]\n]*)?\]\]|\]\((?!\w+:)([^)\s]+\.md)(?:#[^)]*)?\)/gi;
/** Files a vault can hold beside its notes: a link to one is not a note to write. */
const NOT_A_NOTE = /\.(png|jpe?g|gif|svg|webp|avif|pdf|mp[34]|m4a|wav|webm|mov|canvas|base)$/i;

const withoutCode = (content: string): string => content.replace(/```[\s\S]*?```/g, ' ').replace(/`[^`\n]*`/g, ' ');
const key = (title: string): string => title.trim().toLowerCase();
/** The last part of `folder/Name`: how a note is shown and can be linked. */
export const noteName = (title: string): string => title.split('/').filter(Boolean).pop() ?? title;

/** The note a link means: without its heading, its extension and the way there from another folder. */
export function linkTarget(written: string): string {
  const target = written.split('#')[0]!.replace(/\\$/, '').trim().replace(/\.md$/i, '').replace(/^(\.{0,2}\/)+/, '');
  if (!target.includes('%')) return target;
  try {
    return decodeURIComponent(target);
  } catch {
    return target;
  }
}

export const isFile = (target: string): boolean => NOT_A_NOTE.test(target);

export function wikiLinks(content: string): string[] {
  const titles = new Map<string, string>();
  for (const match of withoutCode(content).matchAll(LINK)) {
    const title = linkTarget(match[1] ?? match[2]!);
    if (title && !isFile(title) && !titles.has(key(title))) titles.set(key(title), title);
  }
  return [...titles.values()];
}

// A vault holds hundreds of notes and the page asks about them at every keystroke: what was read once
// is kept for as long as the note, or the list of notes, is the same object.
const linksRead = new WeakMap<BrainNote, string[]>();
export function linksOf(note: BrainNote): string[] {
  let links = linksRead.get(note);
  if (!links) linksRead.set(note, (links = wikiLinks(note.content)));
  return links;
}

const indexes = new WeakMap<readonly BrainNote[], Map<string, BrainNote[]>>();
function byTitle(notes: readonly BrainNote[]): Map<string, BrainNote[]> {
  let index = indexes.get(notes);
  if (index) return index;
  index = new Map();
  for (const note of notes) {
    for (const name of new Set([key(note.title), key(noteName(note.title))])) {
      const same = index.get(name);
      if (same) same.push(note);
      else index.set(name, [note]);
    }
  }
  indexes.set(notes, index);
  return index;
}

/** Every note a title can mean: its full title or its name, else the end of its path, else the last part. */
export function notesNamed<T extends BrainNote>(notes: readonly T[], title: string): T[] {
  const index = byTitle(notes) as Map<string, T[]>;
  const wanted = key(title);
  const exact = index.get(wanted);
  if (exact || !wanted.includes('/')) return exact ?? [];
  const named = index.get(key(noteName(title))) ?? [];
  const along = named.filter((note) => key(note.title).endsWith(`/${wanted}`));
  return along.length ? along : named;
}

/** The note a title means when it is written in `from`: its own scope wins. */
export function noteMeant<T extends BrainNote>(notes: readonly T[], from: BrainNote, title: string): T | undefined {
  const others = notesNamed(notes, title).filter((other) => other.id !== from.id);
  return others.find((other) => other.scope === from.scope) ?? others[0];
}

export function brainLinks(notes: BrainNote[]): BrainLink[] {
  const ids = new Set(notes.map((note) => note.id));
  const seen = new Set<string>();
  const links: BrainLink[] = [];
  const add = (from: string, to: string, kind: LinkKind): void => {
    const pair = from < to ? `${from} ${to}` : `${to} ${from}`;
    if (from === to || seen.has(pair)) return;
    seen.add(pair);
    links.push({ from, to, kind });
  };

  for (const note of notes) {
    for (const title of linksOf(note)) {
      const target = noteMeant(notes, note, title);
      if (target) add(note.id, target.id, 'written');
    }
  }
  for (const note of notes) {
    if (note.sourceEntryId && ids.has(note.sourceEntryId)) add(note.sourceEntryId, note.id, 'promoted');
  }
  return links;
}

export function missingLinks(notes: BrainNote[]): Array<{ from: string; title: string }> {
  return notes.flatMap((note) =>
    linksOf(note)
      .filter((title) => notesNamed(notes, title).length === 0)
      .map((title) => ({ from: note.id, title })),
  );
}

export function brainHealth(notes: BrainNote[], links: BrainLink[]): BrainHealth {
  const linked = new Set(links.flatMap((link) => [link.from, link.to]));
  return {
    orphans: notes.filter((note) => !linked.has(note.id)).map((note) => note.id),
    missing: missingLinks(notes).length,
    // A note in a folder is listed under two names: only the same full title is a duplicate.
    duplicates: [...byTitle(notes).entries()]
      .map(([name, group]) => group.filter((note) => key(note.title) === name)).filter((group) => group.length > 1).map((group) => group.map((note) => note.id)),
  };
}
