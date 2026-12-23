import { describe, expect, it } from 'vitest';
import { labelLines, placeLabel } from './graphLabels';

describe('the names of the graph', () => {
  it('breaks a long name in two lines and keeps its end', () => {
    expect(labelLines('Short name')).toEqual(['Short name']);
    expect(labelLines('How this agent names test files')).toEqual(['How this agent names', 'test files']);
    const [first, second] = labelLines('How this agent names test files in the desktop package');
    expect(first).toBe('How this agent names');
    expect(second).toBe('…the desktop package');
    expect(labelLines('x'.repeat(60)).every((line) => line.length <= 22)).toBe(true);
  });

  it('goes above its dot when another dot is below, then beside it, and nowhere when all is taken', () => {
    const own = { x: 200, y: 200, r: 8 };
    expect(placeLabel(0, [own], [], 120, 14, 390)!.y0).toBe(212);
    const below = { x: 250, y: 220, r: 8 };
    expect(placeLabel(0, [own, below], [], 120, 14, 390)!.y1).toBe(188);
    const above = { x: 160, y: 180, r: 8 };
    expect(placeLabel(0, [own, below, above], [], 120, 14, 390)).toEqual({ x0: 208, y0: 193, x1: 328, y1: 207 });
    const right = { x: 230, y: 200, r: 8 };
    expect(placeLabel(0, [own, below, above, right], [], 120, 14, 390)!.x1).toBe(192);
    expect(placeLabel(0, [own, below, above, right, { x: 170, y: 200, r: 8 }], [], 120, 14, 390)).toBeNull();
    expect(placeLabel(0, [own], [{ x0: 0, y0: 205, x1: 390, y1: 230 }], 120, 14, 390)!.y1).toBe(188);
  });

  it('stays inside the canvas', () => {
    expect(placeLabel(0, [{ x: 10, y: 50, r: 6 }], [], 120, 14, 390)!.x0).toBe(4);
    expect(placeLabel(0, [{ x: 380, y: 50, r: 6 }], [], 120, 14, 390)!.x1).toBe(386);
  });
});
