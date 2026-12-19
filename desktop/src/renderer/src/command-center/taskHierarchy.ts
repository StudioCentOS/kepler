/** The board's cards as the tree they form: parents, children at any depth, progress and filters. */
import type { Task } from '../../../shared/commandCenter';

export interface TreeNode {
  task: Task;
  children: TreeNode[];
}

export interface Forest {
  roots: TreeNode[];
  byId: Map<string, TreeNode>;
}

export type TreeFilterKind = 'all' | 'open' | 'blocked' | 'late';

export interface TreeFilter {
  kind: TreeFilterKind;
  /** Only the tasks given to this agent. */
  agentId?: string;
}

export interface Progress {
  done: number;
  total: number;
  /** Whole percent. */
  percent: number;
}

const keyNumber = (key: string): number => Number(key.match(/(\d+)$/)?.[1] ?? 0);

/** Siblings read in the order the server keeps them, and in creation order where it ties. */
export function bySiblingOrder(a: Task, b: Task): number {
  return (a.position ?? 0) - (b.position ?? 0) || a.createdAt.localeCompare(b.createdAt) || keyNumber(a.key) - keyNumber(b.key);
}

/**
 * Builds the forest. A card whose parent is missing (another project, or not loaded) is a root, and
 * so is every card of a loop, so a bad link can never make the board loop or lose a card.
 */
export function buildForest(tasks: readonly Task[]): Forest {
  const byId = new Map<string, TreeNode>(tasks.map((task) => [task.id, { task, children: [] }]));
  const parentOf = (task: Task): string | undefined => (task.parentId && task.parentId !== task.id && byId.has(task.parentId) ? task.parentId : undefined);
  const inLoop = (task: Task): boolean => {
    const seen = new Set<string>([task.id]);
    let up = parentOf(task);
    while (up) {
      if (up === task.id) return true;
      if (seen.has(up)) return false;
      seen.add(up);
      up = parentOf(byId.get(up)!.task);
    }
    return false;
  };
  const roots: TreeNode[] = [];
  for (const node of byId.values()) {
    const parent = inLoop(node.task) ? undefined : parentOf(node.task);
    if (parent) byId.get(parent)!.children.push(node);
    else roots.push(node);
  }
  const sort = (nodes: TreeNode[]): void => {
    nodes.sort((a, b) => bySiblingOrder(a.task, b.task));
    for (const node of nodes) sort(node.children);
  };
  sort(roots);
  return { roots, byId };
}

export function descendants(node: TreeNode): TreeNode[] {
  return node.children.flatMap((child) => [child, ...descendants(child)]);
}

/** The leaves under a node: a parent is done when its leaves are. Null for a card with no children. */
export function progressOf(node: TreeNode): Progress | null {
  if (node.children.length === 0) return null;
  const leaves = descendants(node).filter((item) => item.children.length === 0);
  const done = leaves.filter((leaf) => leaf.task.status === 'done').length;
  return { done, total: leaves.length, percent: Math.round((done / leaves.length) * 100) };
}

export function ancestorsOf(forest: Forest, id: string): TreeNode[] {
  const chain: TreeNode[] = [];
  const parentOf = new Map<string, TreeNode>();
  for (const node of forest.byId.values()) for (const child of node.children) parentOf.set(child.task.id, node);
  for (let up = parentOf.get(id); up; up = parentOf.get(up.task.id)) chain.unshift(up);
  return chain;
}

export function isLate(task: Pick<Task, 'dueDate' | 'status'>, today: string): boolean {
  return Boolean(task.dueDate) && task.status !== 'done' && (task.dueDate as string).slice(0, 10) < today;
}

export function matchesTreeFilter(task: Task, filter: TreeFilter, today: string): boolean {
  if (filter.agentId && task.assigneeAgentId !== filter.agentId) return false;
  if (filter.kind === 'open') return task.status !== 'done';
  if (filter.kind === 'blocked') return task.status === 'blocked';
  if (filter.kind === 'late') return isLate(task, today);
  return true;
}

export const isFiltering = (filter: TreeFilter): boolean => filter.kind !== 'all' || Boolean(filter.agentId);

/** The tasks that match, and the branches leading to them, so a filtered view keeps its hierarchy. */
export function visibleIds(forest: Forest, matches: (task: Task) => boolean): Set<string> {
  const shown = new Set<string>();
  const walk = (node: TreeNode): boolean => {
    let any = matches(node.task);
    for (const child of node.children) any = walk(child) || any;
    if (any) shown.add(node.task.id);
    return any;
  };
  for (const root of forest.roots) walk(root);
  return shown;
}

/** A card can go anywhere but under itself or under something that hangs below it. */
export function canMoveUnder(forest: Forest, id: string, parentId: string | undefined): boolean {
  if (!parentId) return true;
  const node = forest.byId.get(id);
  if (!node || !forest.byId.has(parentId) || parentId === id) return false;
  return !descendants(node).some((item) => item.task.id === parentId);
}

export type DropZone = 'before' | 'inside' | 'after';

export interface Placement {
  parentId?: string;
  beforeId?: string;
}

/** Where a card dropped on `target` lands: inside it as the last child, or beside it. */
export function placementFor(forest: Forest, target: TreeNode, zone: DropZone): Placement {
  if (zone === 'inside') return { parentId: target.task.id };
  const parentId = target.task.parentId && forest.byId.has(target.task.parentId) ? target.task.parentId : undefined;
  const siblings = parentId ? forest.byId.get(parentId)!.children : forest.roots;
  if (zone === 'before') return { parentId, beforeId: target.task.id };
  const next = siblings[siblings.findIndex((item) => item.task.id === target.task.id) + 1];
  return { parentId, beforeId: next?.task.id };
}

/** The zone of a row the pointer is over: the top and bottom quarters are beside it, the rest inside. */
export function zoneAt(offsetY: number, height: number): DropZone {
  const share = height > 0 ? offsetY / height : 0.5;
  return share < 0.25 ? 'before' : share > 0.75 ? 'after' : 'inside';
}

export function deleteTaskPrompt(task: Pick<Task, 'key' | 'title'>, below: number): string {
  const what = below === 0 ? '' : ` and its ${below} sub-task${below === 1 ? '' : 's'}`;
  return `Delete ${task.key} "${task.title}"${what}? This cannot be undone.`;
}
