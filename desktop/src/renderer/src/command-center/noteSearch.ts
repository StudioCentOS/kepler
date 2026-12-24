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
function matching(note: BrainNoteRecord, words: string[]): string {
  const body = note.content.slice(frontMatter(note.content)?.end ?? 0);
  const name = noteName(note.title).toLowerCase();
  const count = (text: string): number => words.filter((word) => text.toLowerCase().includes(word)).length;
  // The line that says most of the words, the first of them.
  let line = '';
  for (const text of body.split('\n')) {
    if (count(text) <= count(line)) continue;
    const read = plain(text);
    if (read.toLowerCase() !== name && count(read) > count(line)) line = read;
    if (count(line) === words.length) break;
  }
  const first = words.map((word) => line.toLowerCase().indexOf(word)).filter((at) => at >= 0);
  const start = first.length ? Math.max(0, Math.min(...first) - 40) : 0;
  return `${start > 0 ? '…' : ''}${line.slice(start, start + 110)}${line.length > start + 110 ? '…' : ''}`;
}

/** At most `limit` notes, best first, and how many there are in all. */
export function searchNotes(notes: BrainNoteRecord[], query: string, limit = 60): { found: Found[]; total: number } {
  const needle = query.trim().toLowerCase().replace(/\s+/g, ' ');
  const words = [...new Set(needle.split(' '))];
  if (!needle) return { found: [], total: 0 };
  const rank = (note: BrainNoteRecord): number => {
    const name = noteName(low(note).title);
    return name === needle ? 0 : name.startsWith(needle) ? 1 : name.includes(needle) ? 2 : low(note).title.includes(needle) ? 3 : words.every((word) => low(note).title.includes(word)) ? 4 : low(note).all.includes(needle) ? 5 : 6;
  };
  const all = notes.filter((note) => words.every((word) => low(note).all.includes(word))).map((note) => ({ note, at: rank(note) }));
  all.sort((a, b) => a.at - b.at || noteName(a.note.title).localeCompare(noteName(b.note.title)));
  return { found: all.slice(0, limit).map(({ note }) => ({ note, line: matching(note, words) })), total: all.length };
}
