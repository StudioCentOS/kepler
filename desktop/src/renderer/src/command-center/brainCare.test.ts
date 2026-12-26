import { describe, expect, it } from 'vitest';
import type { BrainNoteRecord } from '../../../shared/brainNotes';
import { brainCare } from './brainCare';
import { vaultFiles, writeFiles, type WritableFolder } from './vaultExport';

const now = Date.parse('2026-12-23T00:00:00Z');
const note = (id: string, title: string, content: string, more: Partial<BrainNoteRecord> = {}): BrainNoteRecord =>
  ({ id, scope: 'project', scopeId: 'p', kind: 'context', title, content, tags: [], status: 'active', version: 1, sourceEntryId: null, updatedAt: '2026-12-01T00:00:00Z', ...more });

describe('brainCare', () => {
  it('names what needs a hand and nothing else', () => {
    const notes = [
      note('fine', 'Payments', 'Refunds take a day.'),
      note('empty', 'Shipping', '  '),
      note('draft', 'Returns', 'Thirty days.', { status: 'draft' }),
      note('one', 'Rules', 'See [[Nowhere]].'),
      note('two', 'rules', 'Be brief.', { scope: 'team' }),
      note('old', 'Prices', 'Ten a month.', { updatedAt: '2026-05-01T00:00:00Z' }),
    ];
    const found = Object.fromEntries(brainCare(notes, now).map((group) => [group.title, group.items.map((item) => item.detail ?? item.id)]));
    expect(found).toEqual({
      Empty: ['empty'],
      'Kept from the agents': ['draft'],
      'Same name': ['one', 'two'],
      'Links to notes that do not exist': ['Nowhere'],
      'Not changed for six months': ['old'],
    });
    // A note its owner keeps for themselves is a choice: it is listed, not counted as wrong.
    expect(brainCare(notes, now).filter((group) => group.choice).map((group) => group.title)).toEqual(['Kept from the agents']);
    expect(brainCare([notes[0]!], now)).toEqual([]);
  });
});

describe('the Brain as a folder', () => {
  const vaults = [{ id: 'project', scope: 'project' as const, label: 'Shop' }] as Parameters<typeof vaultFiles>[1];

  it('keeps folders and tags, and never two notes in one file', () => {
    const files = vaultFiles([note('a', 'Ideas/First: one', 'Hi [[Second]]', { tags: ['x'] }), note('b', 'ideas/first- one', 'Lower'), note('c', '../../etc/passwd', 'no')], vaults);
    expect(files.map((file) => file.path.join('/'))).toEqual(['Shop/Ideas/First- one.md', 'Shop/ideas/first- one 2.md', 'Shop/Untitled/Untitled/etc/passwd.md']);
    expect(files[0]!.text).toBe('---\ntags: ["x"]\n---\nHi [[Second]]');
    expect(files[1]!.text).toBe('Lower');
  });

  it('writes every note in its folder', async () => {
    const disk = new Map<string, string>();
    const folder = (at: string): WritableFolder => ({
      getDirectoryHandle: async (name) => folder(`${at}${name}/`),
      getFileHandle: async (name) => ({ createWritable: async () => ({ write: async (text) => void disk.set(at + name, text), close: async () => undefined }) }),
    });
    await writeFiles(folder(''), vaultFiles([note('a', 'Ideas/First', 'Hi')], vaults));
    expect([...disk]).toEqual([['Shop/Ideas/First.md', 'Hi']]);
  });
});
