// Where the names of the graph go: at most two short lines, never over a dot or another name.

/** The longest line of a resting name, in characters. */
export const LINE_CHARS = 22;

/** `text` in at most two lines. What does not fit is cut in the middle: names often differ at the end. */
export function labelLines(text: string, line = LINE_CHARS): string[] {
  const label = text.trim();
  if (label.length <= line) return [label];
  const space = label.lastIndexOf(' ', line);
  const cut = space > line / 3 ? space : line;
  const first = label.slice(0, cut).trimEnd();
  const rest = label.slice(cut).trimStart();
  if (rest.length <= line) return [first, rest];
  const end = rest.slice(rest.length - line + 1);
  const word = end.indexOf(' ');
  return [first, `…${word >= 0 && word < line / 2 ? end.slice(word + 1) : end}`];
}

export interface Box {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

export interface Dot {
  x: number;
  y: number;
  r: number;
}

const GAP = 4;

const boxesMeet = (a: Box, b: Box): boolean => a.x0 < b.x1 && a.x1 > b.x0 && a.y0 < b.y1 && a.y1 > b.y0;

function covers(box: Box, dot: Dot): boolean {
  const dx = dot.x - Math.max(box.x0, Math.min(dot.x, box.x1));
  const dy = dot.y - Math.max(box.y0, Math.min(dot.y, box.y1));
  return dx * dx + dy * dy < dot.r * dot.r;
}

/**
 * The place of a name of `width` by `height` beside its own dot: below it, else above, at its right
 * or at its left. It stays inside a canvas `room` wide. Nothing when every place is taken.
 */
export function placeLabel(own: number, dots: readonly Dot[], taken: readonly Box[], width: number, height: number, room: number): Box | null {
  const dot = dots[own]!;
  const centred = Math.max(GAP, Math.min(dot.x - width / 2, room - GAP - width));
  const beside = dot.y - height / 2;
  const places: Array<[number, number]> = [
    [centred, dot.y + dot.r + GAP],
    [centred, dot.y - dot.r - GAP - height],
  ];
  if (dot.x + dot.r + width + GAP <= room) places.push([dot.x + dot.r, beside]);
  if (dot.x - dot.r - width >= GAP) places.push([dot.x - dot.r - width, beside]);
  for (const [x0, y0] of places) {
    const box = { x0, y0, x1: x0 + width, y1: y0 + height };
    if (!taken.some((other) => boxesMeet(box, other)) && !dots.some((other, i) => i !== own && covers(box, other))) return box;
  }
  return null;
}
