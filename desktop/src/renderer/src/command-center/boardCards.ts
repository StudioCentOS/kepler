// The cards of a project as blocks on its whiteboard: one section per status, one note per card.
import type { Task, TaskStatus } from '../../../shared/commandCenter';
import { BOARD_COLUMNS } from './hyperBoard';
import { FIRST_PAGE, type BoardColor, type BoardElement } from './boardModel';

const NOTE = { w: 200, h: 84 };
const GAP = 16;
const PAD = 16;
const HEAD = 44;
const SECTION_W = NOTE.w + PAD * 2;

const COLOR: Record<TaskStatus, BoardColor> = {
  backlog: 'gray',
  todo: 'blue',
  in_progress: 'yellow',
  in_review: 'purple',
  blocked: 'pink',
  done: 'green',
};

export const cardElementId = (task: Pick<Task, 'id'>): string => `card:${task.id}`;
const sectionId = (status: TaskStatus, page: string): string => `lane:${status}:${page}`;
const noteText = (task: Pick<Task, 'key' | 'title'>): string => `${task.key}  ${task.title}`.slice(0, 500);

/**
 * Adds the cards that are not on the page yet and refreshes the words and colour of the ones that are.
 * A card a person has moved stays where they put it; a new card goes under the last one of its column.
 * Running it twice changes nothing the second time.
 */
export function placeCards(all: readonly BoardElement[], tasks: readonly Task[], page: string = FIRST_PAGE): BoardElement[] {
  const where = page === FIRST_PAGE ? {} : { page };
  const onPage = (el: BoardElement): boolean => (el.page ?? FIRST_PAGE) === page;
  const have = new Map(all.filter(onPage).map((el) => [el.id, el]));
  const added: BoardElement[] = [];
  const bottoms = new Map<TaskStatus, number>();

  BOARD_COLUMNS.forEach((column, index) => {
    const section = have.get(sectionId(column.status, page));
    const x = section?.x ?? index * (SECTION_W + GAP);
    const y = section?.y ?? 0;
    if (!section) {
      added.push({ id: sectionId(column.status, page), type: 'section', ...where, x, y, w: SECTION_W, h: HEAD + PAD, text: column.label, color: COLOR[column.status] });
    }
    const placed = [...have.values()].filter((el) => el.id.startsWith('card:') && el.x >= x && el.x < x + SECTION_W);
    const lowest = placed.reduce((low, el) => Math.max(low, el.y + el.h), y + HEAD - GAP);
    bottoms.set(column.status, lowest);
  });

  const number = (task: Pick<Task, 'key'>): number => Number(task.key.match(/(\d+)$/)?.[1] ?? 0);
  const next: BoardElement[] = [];
  // Oldest first, so a column reads in the order the cards were made.
  for (const task of [...tasks].sort((a, b) => number(a) - number(b))) {
    const id = cardElementId(task);
    const status = task.status;
    const existing = have.get(id);
    if (existing) {
      next.push({ ...existing, text: noteText(task), color: COLOR[status] });
      continue;
    }
    const column = BOARD_COLUMNS.findIndex((c) => c.status === status);
    const sectionX = have.get(sectionId(status, page))?.x ?? column * (SECTION_W + GAP);
    const top = (bottoms.get(status) ?? HEAD) + GAP;
    bottoms.set(status, top + NOTE.h);
    added.push({ id, type: 'shape', kind: 'note', ...where, x: sectionX + PAD, y: top, w: NOTE.w, h: NOTE.h, text: noteText(task), color: COLOR[status] });
  }

  const refreshed = new Map(next.map((el) => [el.id, el]));
  const merged = all.map((el) => refreshed.get(el.id) ?? el);
  // A section grows to hold its notes, never shrinks under a person's own sizing.
  const everything = [...merged, ...added];
  return everything.map((el) => {
    const status = BOARD_COLUMNS.find((c) => sectionId(c.status, page) === el.id)?.status;
    if (!status) return el;
    const bottom = bottoms.get(status) ?? el.y + el.h;
    return { ...el, h: Math.max(el.h, bottom - el.y + PAD) };
  });
}
