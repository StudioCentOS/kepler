// A roadmap kept as boxes in a Markdown file, turned into cards: a heading becomes the card its boxes sit under.
import type { Task, TaskStatus } from '../../../shared/commandCenter';

export interface ListedCard {
  title: string;
  description: string;
  status: TaskStatus;
  /** Index of the card above it in the list. */
  parent?: number;
}

const TITLE = 160;
const DESCRIPTION = 4000;
const BOX = /^(\s*)[-*+] \[([ xX~/-])\]\s+(.+)$/;
const STATUS: Record<string, TaskStatus> = { ' ': 'todo', x: 'done', X: 'done', '~': 'in_progress', '/': 'in_progress', '-': 'in_progress' };

const plain = (text: string): string => text.replace(/[`*]|(?<!\w)_|_(?!\w)/g, '').replace(/\[([^\]]+)\]\([^)]*\)/g, '$1').replace(/\s+/g, ' ').trim();

/** The first sentence, with the code it starts with (`F1.2`) kept in front. */
function titleOf(text: string): string {
  const code = /^`([^`]+)`\s*/.exec(text);
  const rest = plain(text.slice(code?.[0].length ?? 0));
  const end = rest.search(/[.;:](\s|$)/);
  const first = (end > 3 ? rest.slice(0, end) : rest).replace(/[.;:]+$/, '');
  const title = code ? `${plain(code[1]!)} · ${first}` : first;
  return title.length > TITLE ? `${title.slice(0, TITLE - 1)}…` : title;
}

export function readChecklist(markdown: string): ListedCard[] {
  const cards: ListedCard[] = [];
  let heading = '';
  let section: number | undefined;
  let open: Array<{ indent: number; index: number }> = [];
  let fenced = false;
  for (const line of markdown.replace(/<!--[\s\S]*?-->/g, '').split(/\r?\n/)) {
    if (/^\s*(```|~~~)/.test(line)) fenced = !fenced;
    if (fenced) continue;
    const title = /^#{2,6}\s+(.+?)\s*#*$/.exec(line);
    if (title) {
      heading = plain(title[1]!);
      section = undefined;
      open = [];
      continue;
    }
    const box = BOX.exec(line);
    if (box) {
      if (heading && section === undefined) section = cards.push({ title: heading.slice(0, TITLE), description: '', status: 'todo' }) - 1;
      const indent = box[1]!.replace(/\t/g, '    ').length;
      open = open.filter((above) => above.indent < indent);
      const parent = open[open.length - 1]?.index ?? section;
      const index = cards.push({ title: titleOf(box[3]!), description: box[3]!.slice(0, DESCRIPTION), status: STATUS[box[2]!]!, parent }) - 1;
      open.push({ indent, index });
    } else if (/^\s{2,}\S/.test(line) && open.length > 0) {
      const last = cards[open[open.length - 1]!.index]!;
      last.description = `${last.description}\n${line.trim()}`.slice(0, DESCRIPTION);
    } else if (line.trim()) {
      open = [];
    }
  }
  // A heading is where its boxes are: done when they all are.
  for (let i = cards.length - 1; i >= 0; i -= 1) {
    const under = cards.filter((card) => card.parent === i);
    if (cards[i]!.description || under.length === 0) continue;
    if (under.every((card) => card.status === 'done')) cards[i]!.status = 'done';
    else if (under.some((card) => card.status !== 'todo')) cards[i]!.status = 'in_progress';
  }
  return cards;
}

/** What two versions of one box have in common: its code when it has one, else its words. */
const sameAs = (title: string): string => (/^(\S*\d\S*) · /.exec(title)?.[1] ?? title).toLowerCase();

/** The card that is already on the board for each one of the list. It stays as it is: the board knows better. */
export function alreadyThere(list: ListedCard[], tasks: Array<Pick<Task, 'id' | 'title' | 'projectId'>>, projectId: string): Array<string | undefined> {
  const here = new Map(tasks.filter((task) => task.projectId === projectId).map((task) => [sameAs(task.title), task.id]));
  return list.map((card) => here.get(sameAs(card.title)));
}

/** Creates the missing cards from the top down, each under its own, and gives back how many. */
export async function bringIn(list: ListedCard[], there: Array<string | undefined>, create: (card: ListedCard, parentId?: string) => Promise<string>, tick?: (made: number) => void): Promise<number> {
  const ids = [...there];
  let made = 0;
  for (const [index, card] of list.entries()) {
    if (ids[index]) continue;
    ids[index] = await create(card, card.parent === undefined ? undefined : ids[card.parent]);
    made += 1;
    tick?.(made);
  }
  return made;
}
