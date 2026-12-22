export interface MenuNode {
  id: string;
  label: string;
  hint?: string;
  section?: string;
  checked?: boolean;
  danger?: boolean;
  dot?: 'owner' | 'project' | 'team' | 'agent';
  /** The id of an agent, to show its face. */
  face?: string;
  /** Replaces the colour of the dot. */
  color?: string;
  shortcut?: string;
  children?: MenuNode[];
  onSelect?: () => void;
}
export interface Box { left: number; right: number; top: number; bottom: number }
export interface Size { width: number; height: number }
export interface SubmenuPlacement { side: 'right' | 'left'; left: number; top: number; maxHeight: number }

const GAP = 4;
const MARGIN = 8;
const ROW_OFFSET = 6;

const clamp = (value: number, min: number, max: number): number => Math.min(Math.max(value, min), max);

export function placeSubmenu(parent: Box, row: Box, size: Size, viewport: Size): SubmenuPlacement {
  const rightLeft = parent.right + GAP;
  const leftLeft = parent.left - GAP - size.width;
  const rightEdge = viewport.width - MARGIN;
  const fitsRight = rightLeft + size.width <= rightEdge;
  const fitsLeft = leftLeft >= MARGIN;
  let side: 'right' | 'left';
  if (fitsRight) {
    side = 'right';
  } else if (fitsLeft) {
    side = 'left';
  } else {
    const rightRoom = rightEdge - rightLeft;
    const leftRoom = parent.left - GAP - MARGIN;
    side = rightRoom >= leftRoom ? 'right' : 'left';
  }
  const left = clamp(side === 'right' ? rightLeft : leftLeft, MARGIN, viewport.width - MARGIN - size.width);
  const maxHeight = Math.min(size.height, viewport.height - MARGIN * 2);
  const top = clamp(row.top - ROW_OFFSET, MARGIN, viewport.height - MARGIN - maxHeight);
  return { side, left, top, maxHeight };
}

const normalize = (value: string): string =>
  value.toLowerCase().normalize('NFD').replace(/[\u0300-\u036f]/g, '');

const matchesQuery = (node: MenuNode, needle: string): boolean =>
  normalize(node.label).includes(needle) || (node.hint !== undefined && normalize(node.hint).includes(needle));

export function filterMenu(nodes: MenuNode[], query: string): MenuNode[] {
  const needle = normalize(query.trim());
  if (needle === '') return nodes;
  const walk = (items: MenuNode[]): MenuNode[] => {
    const result: MenuNode[] = [];
    for (const node of items) {
      if (matchesQuery(node, needle)) {
        result.push(node);
      } else if (node.children !== undefined) {
        const children = walk(node.children);
        if (children.length > 0) result.push({ ...node, children });
      }
    }
    return result;
  };
  return walk(nodes);
}

export function nextIndex(current: number, delta: 1 | -1, length: number): number {
  if (length <= 0) return -1;
  if (current < 0) return delta === 1 ? 0 : length - 1;
  return (current + delta + length) % length;
}

export function sectionRuns(nodes: MenuNode[]): Array<{ section: string | undefined; items: MenuNode[] }> {
  const runs: Array<{ section: string | undefined; items: MenuNode[] }> = [];
  for (const node of nodes) {
    const last = runs[runs.length - 1];
    if (last !== undefined && last.section === node.section) {
      last.items.push(node);
    } else {
      runs.push({ section: node.section, items: [node] });
    }
  }
  return runs;
}
