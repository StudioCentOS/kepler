import { expect, it } from 'vitest';
import type { BrainNoteRecord } from '../../../shared/brainNotes';
import { searchNotes } from './noteSearch';

const note = (id: string, title: string, content: string, tags: string[] = []): BrainNoteRecord => ({ id, scope: 'owner', scopeId: 'o', kind: 'context', title, content, tags, status: 'draft', version: 1, sourceEntryId: null, updatedAt: '' });
const notes = [
  note('text', 'Diary', `---\ntype: judge\n---\n- **Today** ${'long '.repeat(30)}the [[Court|judge]] said yes`),
  note('folder', 'Judge/Else', 'nothing'),
  note('name', 'Area/Judge', 'nothing', ['law']),
  note('begins', 'Judges of the year', 'nothing'),
];

it('puts names before text, and shows the word that was looked for without the marks', () => {
  const { found, total } = searchNotes(notes, ' JUDGE ');
  expect(found.map(({ note: n }) => n.id)).toEqual(['name', 'begins', 'folder', 'text']);
  expect(found[3]!.line).toMatch(/^….*the judge said yes$/);
  expect(total).toBe(4);
});

it('finds tags, says how many there are, and nothing for nothing', () => {
  expect(searchNotes(notes, '#law').found.map(({ note: n }) => n.id)).toEqual(['name']);
  expect(searchNotes(notes, 'judge', 2)).toMatchObject({ total: 4, found: [{}, {}] });
  expect(searchNotes(notes, ' ').total).toBe(0);
});

it('finds the words in any order, the exact phrase first', () => {
  const both = [note('apart', 'Log', 'one\nThe judge answers Ada'), note('phrase', 'Notes', 'ada judge')];
  const { found } = searchNotes(both, 'ada  judge');
  expect(found.map(({ note: n, line }) => [n.id, line])).toEqual([['phrase', 'ada judge'], ['apart', 'The judge answers Ada']]);
  expect(searchNotes(both, 'judge nobody').total).toBe(0);
});
