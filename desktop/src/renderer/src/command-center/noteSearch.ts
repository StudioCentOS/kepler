// Finding a note by what it says: names first, then text, with the line that matched.
import type { BrainNoteRecord } from '../../../shared/brainNotes';
import { noteName } from './brainGraph';
import { frontMatter } from './vaultModel';

export interface Found {
  note: BrainNoteRecord;
  line: string;
}

// Lower-cased once per note: a vault is megabytes of text and this runs at every keystroke.
const lowered = new WeakMap<BrainNoteRecord, { title: string; all: string }>();
function low(note: BrainNoteRecord): { title: string; all: string } {
  let text = lowered.get(note);
  if (!text) lowered.set(note, (text = { title: note.title.toLowerCase(), all: `${note.title}\n${note.tags.map((tag) => `#${tag}`).join(' ')}\n${note.content}`.toLowerCase() }));
  return text;
}

/** A line of a note as it reads, without the marks that format it. */
export const plain = (line: string): string =>
  line
    .replace(/\[\[(?:[^\]|]*\|)?([^\]]*)\]\]/g, '$1')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/[*`|]+|^\s*(?:#{1,6}|[-+>])\s+/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();

/** The part of the matching line around the word, so the word is always in it. */
function matching(note: BrainNoteRecord, needle: string): string {
  const body = note.content.slice(frontMatter(note.content)?.end ?? 0);
  const name = noteName(note.title).toLowerCase();
  const says = (text: string): boolean => text.toLowerCase().includes(needle) && text.toLowerCase() !== name;
  const line = body.split('\n').filter((text) => text.toLowerCase().includes(needle)).map(plain).find(says) ?? '';
  const start = Math.max(0, line.toLowerCase().indexOf(needle) - 40);
  return `${start > 0 ? '…' : ''}${line.slice(start, start + 110)}${line.length > start + 110 ? '…' : ''}`;
}

/** At most `limit` notes, best first, and how many there are in all. */
export function searchNotes(notes: BrainNoteRecord[], query: string, limit = 60): { found: Found[]; total: number } {
  const needle = query.trim().toLowerCase();
  if (!needle) return { found: [], total: 0 };
  const rank = (note: BrainNoteRecord): number => {
    const name = noteName(low(note).title);
    return name === needle ? 0 : name.startsWith(needle) ? 1 : name.includes(needle) ? 2 : low(note).title.includes(needle) ? 3 : 4;
  };
  const all = notes.filter((note) => low(note).all.includes(needle)).map((note) => ({ note, at: rank(note) }));
  all.sort((a, b) => a.at - b.at || noteName(a.note.title).localeCompare(noteName(b.note.title)));
  return { found: all.slice(0, limit).map(({ note }) => ({ note, line: matching(note, needle) })), total: all.length };
}
