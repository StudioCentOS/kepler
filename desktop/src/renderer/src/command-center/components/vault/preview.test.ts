import { describe, expect, it } from 'vitest';
import { preview, type Piece } from './preview';

const at = (position: number) => [{ from: position, to: position }];
const shown = (text: string, pieces: Piece[], kind: Piece['kind']) => pieces.filter((p) => p.kind === kind).map((p) => text.slice(p.from, p.to));

describe('the live preview of a note', () => {
  const note = '# Title\n\nSome **bold** and [[Palette|the colors]] #design';

  it('hides the marks of a page that is only being read', () => {
    const pieces = preview(note, []);

    expect(shown(note, pieces, 'hide')).toEqual(['# ', '**', '**']);
    expect(pieces.find((p) => p.kind === 'wiki')).toMatchObject({ target: 'Palette', label: 'the colors' });
    expect(pieces).toContainEqual({ kind: 'line', from: 0, to: 0, class: 'kp-md-h1' });
    expect(pieces.filter((p) => p.kind === 'mark' && p.class === 'kp-md-tag').map((p) => note.slice(p.from, p.to))).toEqual(['#design']);
  });

  it('gives back the marks where the cursor is, and only there', () => {
    expect(shown(note, preview(note, at(note.indexOf('bold'))), 'hide')).toEqual(['# ']);
    expect(shown(note, preview(note, at(note.indexOf('colors'))), 'wiki')).toEqual([]);
    expect(shown(note, preview(note, at(2)), 'hide')).toEqual(['**', '**']);
  });

  it('leaves code as written', () => {
    const text = '`[[not a link]] #no`\n\n```\n[[nor this]]\n```';

    expect(preview(text, []).filter((p) => p.kind === 'wiki')).toEqual([]);
    expect(preview(text, []).filter((p) => p.kind === 'mark' && p.class === 'kp-md-tag')).toEqual([]);
  });

  it('draws lists, tasks, rules and links', () => {
    const text = '- one\n- [x] done\n\n---\n\n[site](https://example.com)';
    const pieces = preview(text, []);

    expect(shown(text, pieces, 'bullet')).toEqual(['-']);
    expect(pieces.find((p) => p.kind === 'task')).toMatchObject({ done: true });
    expect(shown(text, pieces, 'rule')).toEqual(['---']);
    expect(pieces.find((p) => p.kind === 'mark' && p.href)).toMatchObject({ href: 'https://example.com' });
    expect(shown(text, pieces, 'hide')).toEqual(['- ', '[', '](https://example.com)']);
  });

  it('draws the properties of a note as properties, not as titles', () => {
    const text = '---\ntype: map\nstate: live\n---\n# Title';
    const pieces = preview(text, []);
    expect(pieces.find((p) => p.kind === 'props')).toMatchObject({ from: 0, rows: [['type', 'map'], ['state', 'live']] });
    expect(pieces.filter((p) => p.kind === 'line').map((p) => p.from)).toEqual([text.indexOf('# Title')]);
    expect(preview(text, at(5)).some((p) => p.kind === 'props')).toBe(false);
  });

  it('opens a link to another note as a note, wherever its path starts', () => {
    expect(preview('[the plan](../area/My%20plan.md)', []).find((p) => p.kind === 'wiki')).toMatchObject({ target: 'area/My plan', label: 'the plan' });
    expect(preview('[web](https://x.dev/a.md)', []).some((p) => p.kind === 'wiki')).toBe(false);
  });

  it('does not draw a first heading that only repeats the name of the note', () => {
    const text = '---\na: b\n---\n\n# My plan\n\n# My plan';
    const same = (pieces: Piece[]) => pieces.filter((p) => p.kind === 'line' && p.class === 'kp-md-same').map((p) => p.from);
    expect(same(preview(text, [], 'My-plan'))).toEqual([text.indexOf('# My plan')]);
    expect(same(preview(text, [], 'Another'))).toEqual([]);
    expect(same(preview(text, at(text.indexOf('plan')), 'My-plan'))).toEqual([]);
  });

  it('draws an embed as the link it holds', () => {
    expect(preview('![[Table.base#A]]', []).find((p) => p.kind === 'wiki')).toMatchObject({ from: 0, target: 'Table.base#A' });
  });

  it('indents a list by its depth', () => {
    const text = '- one\n  - two';
    expect(preview(text, []).filter((p) => p.kind === 'line').map((p) => p.kind === 'line' && p.class)).toEqual(['kp-md-li kp-md-li1', 'kp-md-li kp-md-li2']);
  });

  it('draws a table whole, and shows its source while the cursor is in it', () => {
    const text = 'Before\n\n| A | B |\n| - | - |\n| 1 | [[N]] |';
    const table = preview(text, []).find((p) => p.kind === 'table');

    expect(table).toMatchObject({ rows: [['A', 'B'], ['1', '[[N]]']] });
    expect(preview(text, []).some((p) => p.kind === 'wiki')).toBe(false);
    expect(preview(text, at(text.length)).some((p) => p.kind === 'table')).toBe(false);
  });
});
