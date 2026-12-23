// The elements of a whiteboard: what is stored, what a person draws and what the Orchestrator writes.

export const BOARD_COLORS = ['gray', 'blue', 'green', 'yellow', 'orange', 'pink', 'purple'] as const;
export type BoardColor = (typeof BOARD_COLORS)[number];
export type ShapeKind = 'box' | 'ellipse' | 'diamond' | 'note';
/** `page` and `reply` are elements too, so saving, merging and undo treat them like the rest. */
export type BoardType = 'shape' | 'section' | 'text' | 'stroke' | 'arrow' | 'table' | 'image' | 'comment' | 'reply' | 'page';
export const FIRST_PAGE = 'p0';

export interface BoardElement {
  id: string;
  type: BoardType;
  kind?: ShapeKind;
  x: number;
  y: number;
  w: number;
  h: number;
  text: string;
  color: BoardColor;
  /** A pen line: x0, y0, x1, y1… from the element's corner. */
  points?: number[];
  /** An arrow's ends; a reply's `from` is its comment. */
  from?: string;
  to?: string;
  /** Missing means the first page. */
  page?: string;
  rows?: string[][];
  src?: string;
  /** Who wrote a comment or a reply. */
  by?: string;
}

/** What the Orchestrator may write: positions are its own, ids only join its arrows. */
export interface BoardShape {
  id?: string;
  kind: ShapeKind | 'section' | 'text' | 'arrow' | 'table';
  rows?: string[][];
  text?: string;
  x?: number;
  y?: number;
  w?: number;
  h?: number;
  color?: string;
  from?: string;
  to?: string;
}

export const SIZES: Record<Exclude<BoardShape['kind'], 'arrow'>, { w: number; h: number }> = {
  box: { w: 220, h: 100 },
  ellipse: { w: 200, h: 110 },
  diamond: { w: 180, h: 130 },
  note: { w: 180, h: 180 },
  section: { w: 560, h: 340 },
  text: { w: 320, h: 48 },
  table: { w: 420, h: 160 },
};

const TYPES: readonly BoardType[] = ['shape', 'section', 'text', 'stroke', 'arrow', 'table', 'image', 'comment', 'reply', 'page'];
// Only raster pictures carried inside the drawing: no address is ever fetched.
const PICTURE = /^data:image\/(png|jpeg|webp|gif);base64,[A-Za-z0-9+/]+={0,2}$/;

export const EMPTY_TABLE = (): string[][] => [['', '', ''], ['', '', ''], ['', '', '']];

/** A grid of words, at most 50 rows by 20 columns, every row as long as the first. */
export function readRows(value: unknown): string[][] {
  if (!Array.isArray(value) || !Array.isArray(value[0]) || !value[0].length) return EMPTY_TABLE();
  const columns = Math.min(value[0].length, 20);
  return value.slice(0, 50).map((row: unknown) =>
    Array.from({ length: columns }, (_, i) => {
      const cell = (row as unknown[] | null)?.[i];
      return typeof cell === 'string' ? cell.slice(0, 500) : '';
    }),
  );
}
const number = (value: unknown, fallback: number): number => (typeof value === 'number' && Number.isFinite(value) ? value : fallback);
export const colorOf = (value: unknown, fallback: BoardColor = 'gray'): BoardColor =>
  BOARD_COLORS.includes(value as BoardColor) ? (value as BoardColor) : fallback;

/** Stored content is read as untrusted: what is not an element is left out. */
export function readElements(content: unknown): BoardElement[] {
  const list = (content as { elements?: unknown } | null)?.elements;
  if (!Array.isArray(list)) return [];
  return list.flatMap((raw: Partial<BoardElement> | null): BoardElement[] => {
    if (!raw || typeof raw.id !== 'string' || !TYPES.includes(raw.type as BoardType)) return [];
    if (raw.type === 'image' && !PICTURE.test(raw.src ?? '')) return [];
    return [
      {
        ...raw,
        ...(raw.type === 'table' ? { rows: readRows(raw.rows) } : {}),
        id: raw.id,
        type: raw.type as BoardType,
        x: number(raw.x, 0),
        y: number(raw.y, 0),
        w: number(raw.w, 200),
        h: number(raw.h, 100),
        text: typeof raw.text === 'string' ? raw.text : '',
        color: colorOf(raw.color),
      },
    ];
  });
}

/** `tag` tells two windows apart, so both can add at once without taking the same id. */
export function nextId(elements: BoardElement[], tag = ''): () => string {
  let highest = elements.reduce((max, el) => Math.max(max, Number(/^e(\d+)/.exec(el.id)?.[1] ?? 0)), 0);
  return () => `e${++highest}${tag}`;
}

export const pageOf = (el: BoardElement): string => el.page ?? FIRST_PAGE;

export function pagesOf(elements: BoardElement[]): Array<{ id: string; name: string }> {
  const named = elements.filter((el) => el.type === 'page');
  return [
    { id: FIRST_PAGE, name: named.find((el) => el.id === FIRST_PAGE)?.text || 'Page 1' },
    ...named.filter((el) => el.id !== FIRST_PAGE).map((el) => ({ id: el.id, name: el.text || 'Page' })),
  ];
}

/** What belongs on the canvas of one page. */
export const onPage = (elements: BoardElement[], page: string): BoardElement[] =>
  elements.filter((el) => el.type !== 'page' && el.type !== 'reply' && pageOf(el) === page);

/** Removes elements with what would be left hanging: arrows, replies, the content of a page. */
export function without(elements: BoardElement[], ids: ReadonlySet<string>): BoardElement[] {
  const gone = new Set(ids);
  for (const el of elements) if (ids.has(pageOf(el))) gone.add(el.id);
  return elements.filter(
    (el) => !gone.has(el.id) && !(el.type === 'arrow' && (gone.has(el.from!) || gone.has(el.to!))) && !(el.type === 'reply' && gone.has(el.from!)),
  );
}

/** Adds the Orchestrator's shapes under what is already there, so nothing lands on anyone's work. */
export function addShapes(elements: BoardElement[], shapes: BoardShape[]): BoardElement[] {
  const id = nextId(elements);
  const named = new Map<string, string>();
  const added: BoardElement[] = [];
  shapes.forEach((shape, index) => {
    if (shape.kind === 'arrow') return;
    const size = SIZES[shape.kind];
    const plain = shape.kind === 'section' || shape.kind === 'text' || shape.kind === 'table' ? shape.kind : null;
    const el: BoardElement = {
      id: id(),
      type: plain ?? 'shape',
      ...(plain ? {} : { kind: shape.kind as ShapeKind }),
      ...(shape.kind === 'table' ? { rows: readRows(shape.rows) } : {}),
      x: number(shape.x, index * 300),
      y: number(shape.y, 0),
      w: number(shape.w, size.w),
      h: number(shape.h, size.h),
      text: (shape.text ?? '').slice(0, 2000),
      color: colorOf(shape.color, shape.kind === 'note' ? 'yellow' : plain ? 'gray' : 'blue'),
    };
    if (shape.id) named.set(shape.id, el.id);
    added.push(el);
  });

  const placed = onPage(elements, FIRST_PAGE).filter((el) => el.type !== 'arrow');
  if (placed.length && added.length) {
    const dx = Math.min(...placed.map((el) => el.x)) - Math.min(...added.map((el) => el.x));
    const dy = Math.max(...placed.map((el) => el.y + el.h)) + 80 - Math.min(...added.map((el) => el.y));
    for (const el of added) {
      el.x += dx;
      el.y += dy;
    }
  }

  for (const shape of shapes) {
    const from = shape.kind === 'arrow' && shape.from ? named.get(shape.from) : undefined;
    const to = shape.kind === 'arrow' && shape.to ? named.get(shape.to) : undefined;
    if (from && to) added.push({ id: id(), type: 'arrow', from, to, x: 0, y: 0, w: 0, h: 0, text: (shape.text ?? '').slice(0, 200), color: 'gray' });
  }
  // Sections lie under what they frame.
  return [...elements, ...added.sort((a, b) => Number(b.type === 'section') - Number(a.type === 'section'))];
}

/** Keeps what changed here since `base`, and takes everything else from `remote`. */
export function mergeBoards(base: BoardElement[], local: BoardElement[], remote: BoardElement[]): BoardElement[] {
  const map = (list: BoardElement[]): Map<string, BoardElement> => new Map(list.map((el) => [el.id, el]));
  const [was, mine, theirs] = [map(base), map(local), map(remote)];
  const ids = new Set([...theirs.keys(), ...mine.keys()]);
  const merged = [...ids].flatMap((key) => {
    const changedHere = JSON.stringify(mine.get(key)) !== JSON.stringify(was.get(key));
    const el = changedHere ? mine.get(key) : theirs.get(key);
    return el ? [el] : [];
  });
  const alive = new Set(merged.map((el) => el.id));
  return merged.filter(
    (el) => (el.type !== 'arrow' || (alive.has(el.from!) && alive.has(el.to!))) && (el.type !== 'reply' || alive.has(el.from!)) && (!el.page || el.page === FIRST_PAGE || alive.has(el.page)),
  );
}

/** A pen line in board coordinates, as an element with its own box. */
export function strokeFrom(path: Array<{ x: number; y: number }>, id: string, color: BoardColor): BoardElement | null {
  if (path.length < 2) return null;
  const x = Math.min(...path.map((p) => p.x));
  const y = Math.min(...path.map((p) => p.y));
  const points = path.flatMap((p) => [Math.round(p.x - x), Math.round(p.y - y)]);
  return { id, type: 'stroke', x, y, w: Math.max(8, Math.max(...path.map((p) => p.x)) - x), h: Math.max(8, Math.max(...path.map((p) => p.y)) - y), text: '', color, points };
}

/** The section furthest to the left with what lies inside it: what a small screen shows first. */
export function firstSection(elements: readonly BoardElement[]): string[] {
  const first = elements.filter((el) => el.type === 'section').sort((a, b) => a.x - b.x || a.y - b.y)[0];
  if (!first) return [];
  const inside = (el: BoardElement): boolean => el.x >= first.x && el.y >= first.y && el.x + el.w <= first.x + first.w && el.y + el.h <= first.y + first.h;
  return elements.filter((el) => el.type !== 'arrow' && el.type !== 'page' && el.type !== 'reply' && inside(el)).map((el) => el.id);
}
