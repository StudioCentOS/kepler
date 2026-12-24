import { describe, expect, it } from 'vitest';
import type { BrainNoteRecord } from '../../../shared/brainNotes';
import { afterRename, backlinks, findNote, firstNote, folderTree, frontMatter, headings, linkedOnly, noteGraph } from './vaultModel';
import { brainHealth, brainLinks } from './brainGraph';

const note = (id: string, title: string, content = 'x', scope: BrainNoteRecord['scope'] = 'project'): BrainNoteRecord => ({
  id, scope, scopeId: scope, kind: 'context', title, content, tags: [], status: 'draft', version: 1, sourceEntryId: null, updatedAt: '2026-01-01T00:00:00Z',
});

describe('vault model', () => {
  const notes = [note('a', 'design/Palette', 'Colors'), note('b', 'Index', 'intro\nSee [[palette]] and [[Roadmap]].', 'team'), note('c', 'Index', 'x')];

  it('builds folders from the slashes in titles', () => {
    const tree = folderTree(notes);
    expect(tree.folders.map((f) => [f.name, f.notes.map((n) => n.id)])).toEqual([['design', ['a']]]);
    expect(tree.notes.map((n) => n.id)).toEqual(['b', 'c']);
  });

  it('follows a link by the note name, preferring the vault it is written in', () => {
    expect(findNote(notes, 'palette', 'team')?.id).toBe('a');
    expect(findNote(notes, 'index', 'team')?.id).toBe('b');
    expect(findNote(notes, 'index', 'project')?.id).toBe('c');
    expect(brainLinks(notes).map((l) => [l.from, l.to])).toContainEqual(['b', 'a']);
    expect(brainHealth(notes, brainLinks(notes)).duplicates).toEqual([['b', 'c']]);
  });

  it('lists who points here, with the line', () => {
    expect(backlinks(notes, notes[0]!).map((b) => [b.note.id, b.line])).toEqual([['b', 'See [[palette]] and [[Roadmap]].']]);
  });

  it('draws a note not written yet as its own dot, and a local graph around one note', () => {
    expect(noteGraph(notes, { missing: true }).nodes.filter((n) => n.kind === 'missing').map((n) => n.label)).toEqual(['Roadmap']);
    expect(noteGraph(notes).nodes).toHaveLength(3);
    expect(noteGraph(notes, { around: 'a' }).nodes.map((n) => n.id).sort()).toEqual(['a', 'b']);
    expect(linkedOnly(noteGraph(notes)).nodes.map((n) => [n.id, n.kind])).toEqual([['a', 'design'], ['b', ':team']]);
  });

  it('opens on what was read last, else on a page made to start from', () => {
    const all = [note('x', 'Area/Deep', 'x', 'owner'), note('i', 'Area/Sub/Index', 'x', 'owner'), note('h', 'Desk/HOME', 'x', 'owner')];
    expect(firstNote(all)?.id).toBe('h');
    expect(firstNote(all, 'x')?.id).toBe('x');
    expect(firstNote(all, 'gone')?.id).toBe('h');
    expect(firstNote([...all, note('p', 'Own')])?.id).toBe('p');
  });

  it('counts the notes of a folder with the ones inside it', () => {
    const tree = folderTree([note('a', 'A/one'), note('b', 'A/B/two'), note('c', 'three')]);
    expect([tree.count, tree.folders[0]!.count, tree.folders[0]!.folders[0]!.count]).toEqual([3, 2, 1]);
  });

  it('reads the properties at the top of a note, and only there', () => {
    const text = '---\ntype: map\ntags:\n  - one\n  - two\nmade: "2026-01-01"\n---\n# Title';
    expect(frontMatter(text)?.rows).toEqual([['type', 'map'], ['tags', 'one, two'], ['made', '2026-01-01']]);
    expect(headings(text)).toEqual([{ level: 1, text: 'Title', line: 8 }]);
    expect(frontMatter('---\nJust a sentence.\n---')).toBeNull();
    expect(frontMatter('Text\n---\na: b\n---')).toBeNull();
  });

  it('answers at once on a large vault', () => {
    const many = Array.from({ length: 1500 }, (_, i) => note(`n${i}`, `Area/Note number ${i}`, `${'words of the note '.repeat(300)}[[Note number ${(i * 7) % 1500}]] [[Area/Note number ${(i * 13) % 1500}#x]]`));
    const start = performance.now();
    noteGraph(many, { missing: true });
    backlinks(many, many[0]!);
    // It took minutes when each note was searched for the name of every other.
    expect(performance.now() - start).toBeLessThan(1500);
  });

  it('lists the headings with their lines, skipping fenced code', () => {
    expect(headings('# Title\n\n```\n# not one\n```\n## Part')).toEqual([
      { level: 1, text: 'Title', line: 1 },
      { level: 2, text: 'Part', line: 6 },
    ]);
  });

  it('moves links to a renamed note, keeping what they show', () => {
    const moved = (content: string, to: string, others: BrainNoteRecord[] = [], from = 'design/Palette'): string | undefined => {
      const renamed = note('p', from);
      return afterRename([renamed, ...others, note('here', 'Here', content)], renamed, to).find((change) => change.note.id === 'here')?.content;
    };
    expect(moved('[[Palette]] [[design/palette|colors]] [[Other]] `[[Palette]]`', 'design/Colors')).toBe('[[Colors]] [[Colors|colors]] [[Other]] `[[Palette]]`');
    expect(moved('[[Palette#Reds\\|r]] [p](../design/Palette.md#x) [[else/Palette]]', 'New one')).toBe('[[New one#Reds\\|r]] [p](New%20one.md#x) [[else/Palette]]');
    // Two notes with one name: the link says which.
    expect(moved('[[a/Home]] [h](a/Home.md)', 'a/Index', [note('w', 'wiki/index')], 'a/Home')).toBe('[[a/Index]] [h](a/Index.md)');
    expect(moved('[[a/Home]]', 'c/Home', [note('b', 'a2/Home')], 'a/Home')).toBe('[[c/Home]]');
    // A link to the other one does not start to mean the renamed one.
    expect(moved('[[Index]]', 'a/Index', [note('w', 'wiki/index')], 'a/Home')).toBe('[[wiki/index]]');
    expect(moved('[[Palette]]', 'other/Palette')).toBeUndefined();
  });
});
