// Reads the code of the whole app: every call that takes something away is reached only through a question.
import { readdirSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { parseAst, transformWithEsbuild } from 'vite';
import { beforeAll, expect, it } from 'vitest';

type Node = { type: string; [key: string]: unknown };
type Path = Node[];

const ROOT = __dirname;

/** The doors whose question is not next to the call, each with the place that asks. A door that is gone must leave this list, and `x2` says that the file has two. */
const ASKED_ELSEWHERE: Record<string, string> = {
  'useAgentStore.ts removeAgent x2': 'MarketSections asks with agentRemoval before it calls remove',
  'appActions.ts deleteTask': 'needsConfirmation: the card in chat waits for Confirm',
  'appActions.ts deleteRoutine': 'needsConfirmation: the card in chat waits for Confirm',
  'components/AccountEnd.tsx deleteAccount': 'the owner types the address of the account',
  'components/CloudMachines.tsx deleteMachine': 'the owner types the name of the machine',
  'components/ResultActions.tsx removeWorkspaceWorktree': 'the second button says «Yes, throw this work away»',
  'components/LiveWebTerminal.tsx closeWebPtySession x2': 'asks with terminalRemoval when a program is at work in it (LiveWebTerminal.test.ts)',
  'components/PushNotifications.tsx removePushDevice': 'one press turns the device on again',
  'views/LibraryView.tsx deleteLibrary': 'nothing is lost: the file goes to the trash and UndoBar puts it back',
  'views/MissionControlView.tsx restoreCheckpoint': 'AntigravityThreadView asks with rewindRemoval, and Undo asks when the file changed after the edit (AntigravityThreadView.undo.test.tsx)',
  'views/MissionControlView.tsx deleteStreamSession': 'DeleteItem asks «Delete for good?»',
  'views/MissionControlView.tsx deleteGoal': 'GoalsStrip asks with deleteGoalPrompt',
  'views/MissionControlView.tsx deleteTask': 'HyperBoard asks with deleteTaskPrompt',
};

const isNode = (value: unknown): value is Node => !!value && typeof value === 'object' && typeof (value as Node).type === 'string';
function walk(node: Node, visit: (node: Node, path: Path) => void, path: Path = []): void {
  visit(node, path);
  for (const value of Object.values(node)) for (const child of Array.isArray(value) ? value : [value]) if (isNode(child)) walk(child, visit, [...path, node]);
}
const nameOf = (node: unknown): string => (isNode(node) ? String(node.name ?? node.value ?? (isNode(node.property) ? nameOf(node.property) : '')) : '');
const holds = (node: unknown, test: (node: Node) => boolean): boolean => {
  let found = false;
  if (isNode(node)) walk(node, (inner) => (found ||= test(inner)));
  return found;
};
const confirms = (node: unknown): boolean => holds(node, (inner) => inner.type === 'CallExpression' && nameOf(inner.callee) === 'confirm');

async function read(file: string): Promise<Node> {
  const { code } = await transformWithEsbuild(readFileSync(file, 'utf8'), file, { jsx: 'automatic', target: 'esnext', sourcemap: false });
  return parseAst(code) as unknown as Node;
}

/** True when what is at the end of the path runs only after a question. */
function asked(tree: Node, node: Node, path: Path, seen: Set<string> = new Set()): boolean {
  const full = [...path, node];
  for (let at = full.length - 2; at >= 0; at -= 1) {
    const [parent, child] = [full[at]!, full[at + 1]!];
    if (parent.type === 'CallExpression' && nameOf(parent.callee) === 'ask' && (parent.arguments as Node[]).indexOf(child) === 1) return true;
    if (parent.type === 'Property' && nameOf(parent.key) === 'onConfirm') return true;
    if (parent.type === 'IfStatement' && parent.consequent === child && confirms(parent.test)) return true;
    if (parent.type === 'BlockStatement') {
      const before = (parent.body as Node[]).slice(0, (parent.body as Node[]).indexOf(child));
      if (before.some((line) => line.type === 'IfStatement' && confirms(line.test) && holds(line.consequent, (inner) => inner.type === 'ReturnStatement'))) return true;
    }
    // A named function is asked for when each of its uses is.
    const name = parent.type === 'FunctionDeclaration' ? nameOf(parent.id) : parent.type === 'VariableDeclarator' && isNode(parent.init) && /Function|CallExpression/.test(parent.init.type) && at > 1 ? nameOf(parent.id) : '';
    if (!name || /^[A-Z]/.test(name)) continue;
    if (seen.has(name)) return true;
    const uses: Array<[Node, Path]> = [];
    walk(tree, (use, where) => {
      const above = where.at(-1);
      if (use.type === 'Identifier' && use.name === name && use !== parent.id && !(above?.type === 'MemberExpression' && above.property === use) && !(above?.type === 'Property' && above.key === use && above.value !== use)) uses.push([use, where]);
    });
    return uses.length > 0 && uses.every(([use, where]) => asked(tree, use, where, new Set([...seen, name])));
  }
  return false;
}

let removers: Set<string>;
const removes = (node: Node): string => {
  if (node.type !== 'CallExpression') return '';
  const name = nameOf(node.callee);
  if (removers.has(name) && nameOf((node.callee as Node).object) === 'api') return name;
  // The editor extensions go through the desktop bridge and not through the API.
  const action = (argument: unknown): boolean => isNode(argument) && holds(argument, (inner) => inner.type === 'Property' && nameOf(inner.key) === 'action' && nameOf(inner.value) === 'remove');
  return name === 'compatibleEditor' && (node.arguments as Node[]).some(action) ? name : '';
};
const doors = (tree: Node): Array<{ name: string; asked: boolean }> => {
  const found: Array<{ name: string; asked: boolean }> = [];
  walk(tree, (node, path) => {
    const name = removes(node);
    if (name) found.push({ name, asked: asked(tree, node, path) });
  });
  return found;
};

beforeAll(async () => {
  // Restoring a checkpoint writes over files and cuts the conversation, under a name that does not say it.
  removers = new Set(['restoreCheckpoint']);
  walk(await read(join(ROOT, 'apiClient.ts')), (node, path) => {
    const isApi = path.at(-2)?.type === 'VariableDeclarator' && nameOf(path.at(-2)!.id) === 'api';
    // Most are a DELETE; a few, like disconnecting an integration, are a POST with a name that says it.
    if (isApi && node.type === 'Property' && (/^(delete|remove|clear|disconnect|revoke|forget|uninstall|cleanup|discard)/.test(nameOf(node.key)) || holds(node.value, (inner) => inner.type === 'Property' && nameOf(inner.key) === 'method' && nameOf(inner.value) === 'DELETE'))) removers.add(nameOf(node.key));
  });
});

it('finds the calls of the API that take something away', () => {
  expect(removers.size).toBeGreaterThan(30);
  for (const name of ['deleteAgent', 'clearStorePluginSecret', 'disconnectIntegration', 'cleanupWorkspace']) expect(removers).toContain(name);
});

it('tells a door that asks from one that does not', async () => {
  const check = async (body: string): Promise<boolean> => {
    const { code } = await transformWithEsbuild(`function Page() { ${body} }`, 'page.tsx', { jsx: 'automatic', target: 'esnext', sourcemap: false });
    return doors(parseAst(code) as unknown as Node)[0]!.asked;
  };
  const go = 'async function go() { await api.deleteAgent(1); }';
  expect(await check(`${go} return <b onClick={() => void go()} />`)).toBe(false);
  expect(await check(`${go} return <b onClick={() => ask(words, () => void go())} />`)).toBe(true);
  expect(await check(`${go} return <><b onClick={() => ask(words, () => void go())} /><i onClick={go} /></>`)).toBe(false);
  expect(await check('return <b onClick={() => { if (window.confirm("Sure?")) api.deleteAgent(1); }} />')).toBe(true);
  expect(await check('return <b onClick={() => { if (window.confirm("Sure?")) { stay(); } else api.deleteAgent(1); }} />')).toBe(false);
});

it('asks at every door of the app', async () => {
  const files = readdirSync(ROOT, { recursive: true, encoding: 'utf8' }).filter((name) => /\.tsx?$/.test(name) && !/\.test\.tsx?$|\.d\.ts$/.test(name) && name !== 'apiClient.ts');
  const silent = new Map<string, number>();
  let total = 0;
  for (const name of files) {
    const found = doors(await read(join(ROOT, name)));
    total += found.length;
    for (const door of found) {
      const key = `${relative(ROOT, join(ROOT, name))} ${door.name}`;
      if (!door.asked) silent.set(key, (silent.get(key) ?? 0) + 1);
    }
  }
  expect(total).toBeGreaterThan(40);
  // The number of calls is part of the entry: one more does not hide behind the ones that ask.
  expect([...silent].map(([key, calls]) => (calls > 1 ? `${key} x${calls}` : key)).sort()).toEqual(Object.keys(ASKED_ELSEWHERE).sort());
}, 60_000);
