import { describe, expect, it } from 'vitest';
import { addShapes, firstSection, mergeBoards, readElements, strokeFrom, without, type BoardElement } from './boardModel';

const box = (id: string, over: Partial<BoardElement> = {}): BoardElement => ({ id, type: 'shape', kind: 'box', x: 0, y: 0, w: 220, h: 100, text: id, color: 'blue', ...over });

describe('whiteboard model', () => {
  it('gives a small screen the leftmost section with what lies inside it', () => {
    const board = [box('far', { type: 'section', x: 900, w: 300, h: 600 }), box('near', { type: 'section', x: 10, w: 300, h: 600 }), box('in', { x: 40, y: 60 }), box('out', { x: 950, y: 60 })];
    expect(firstSection(board)).toEqual(['near', 'in']);
    expect(firstSection([box('a')])).toEqual([]);
  });
  it('leaves out what is not an element', () => {
    expect(readElements({ elements: [null, { id: 1 }, { id: 'e1', type: 'nope' }, { id: 'e2', type: 'text', color: 'red' }] })).toEqual([
      { id: 'e2', type: 'text', x: 0, y: 0, w: 200, h: 100, text: '', color: 'gray' },
    ]);
    expect(readElements('nonsense')).toEqual([]);
  });

  it('adds the Orchestrator shapes under the drawing, with arrows joined to the new ids', () => {
    const drawn = addShapes([box('e7', { x: 40, y: 200 })], [
      { id: 'a', kind: 'box', text: 'API', x: 0, y: 0 },
      { id: 'b', kind: 'box', text: 'Database', x: 300, y: 0 },
      { kind: 'arrow', from: 'a', to: 'b', text: 'reads' },
      { kind: 'arrow', from: 'a', to: 'missing' },
    ]);
    expect(drawn.map((el) => [el.id, el.type, el.x, el.y])).toEqual([
      ['e7', 'shape', 40, 200],
      ['e8', 'shape', 40, 380],
      ['e9', 'shape', 340, 380],
      ['e10', 'arrow', 0, 0],
    ]);
    expect(drawn[3]).toMatchObject({ from: 'e8', to: 'e9', text: 'reads' });
  });

  it('removes an element with its arrows', () => {
    const board = [box('e1'), box('e2'), box('e3', { type: 'arrow', from: 'e1', to: 'e2' })];
    expect(without(board, new Set(['e1'])).map((el) => el.id)).toEqual(['e2']);
  });

  it('merges what changed here with what arrived from elsewhere', () => {
    const base = [box('e1'), box('e2')];
    const local = [box('e1', { x: 90 })]; // moved e1, removed e2
    const remote = [box('e1'), box('e2'), box('e3')]; // the Orchestrator added e3
    expect(mergeBoards(base, local, remote)).toEqual([box('e1', { x: 90 }), box('e3')]);
  });

  it('boxes a pen line', () => {
    expect(strokeFrom([{ x: 10, y: 20 }, { x: 30, y: 25 }], 'e1', 'pink')).toMatchObject({ x: 10, y: 20, w: 20, h: 8, points: [0, 0, 20, 5] });
    expect(strokeFrom([{ x: 1, y: 1 }], 'e1', 'pink')).toBeNull();
  });
});
