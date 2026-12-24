// A run of workers, read as a swarm: who takes part, what they said to each other and where each
// order stands. Everything comes from the facts the control plane recorded, so the same events cut
// short give the same swarm as it was at that moment, and the graph can be played back.
import { runActivityLine, type RunStreamEvent } from '../../../shared/runActivity';

export type OrderState = 'waiting' | 'working' | 'checking' | 'done' | 'unproven' | 'failed' | 'stopped';

export interface SwarmTask {
  id: string;
  title: string;
  status: string;
  acceptance_criteria: string;
  result_summary?: string | null;
  depends_on?: string[];
  created_at: string;
}

export interface SwarmRun {
  id: string;
  goal: string;
  status: string;
  startedAt: string;
}

export interface SwarmPost {
  seq: number;
  at: string;
  from: string;
  to: string;
  text: string;
  tone: 'say' | 'ok' | 'warn' | 'fail';
  /** The order the post is about, when it is about one. */
  order?: string;
  /** Which of the recorded events the post tells. */
  event: number;
}

export interface SwarmOrder {
  /** The worker's name: the file it works on, as the engine calls it. */
  name: string;
  title: string;
  state: OrderState;
  attempts: number;
  model: string;
  files: string[];
  dependsOn: string[];
  /** Handed in, checked, reviewed. */
  steps: { label: string; state: 'todo' | 'ok' | 'warn' | 'fail' }[];
  /** Why it stands where it stands, in one line. */
  why: string;
}

export interface SwarmMember {
  name: string;
  role: 'Coordinator' | 'Worker' | 'Checks' | 'Reviewer';
  state: OrderState | 'idle';
  model: string;
  posts: number;
}

export interface SwarmEdge {
  from: string;
  to: string;
  count: number;
}

export interface SwarmScene {
  title: string;
  line: string;
  live: boolean;
  status: string;
  orders: SwarmOrder[];
  members: SwarmMember[];
  posts: SwarmPost[];
  edges: SwarmEdge[];
  /** Where the work is, or why it is nowhere. */
  outcome: { tone: SwarmPost['tone']; title: string; detail?: string } | null;
}

export const COORDINATOR = 'orchestrator';
export const CHECKS = 'checks';
export const YOU = 'you';

const TITLE_LENGTH = 90;

function record(value: unknown): Record<string, unknown> {
  return typeof value === 'object' && value !== null ? (value as Record<string, unknown>) : {};
}
const text = (value: unknown): string => (typeof value === 'string' ? value : '');
const list = (value: unknown): string[] => (Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : []);

/** `opencode/openvidia/nvidia/nemotron-3-ultra` is `nemotron-3-ultra` to a person. */
export function shortModel(model: string): string {
  const last = model.split('/').pop() ?? '';
  return last === 'default' || last === 'auto' ? '' : last;
}

/** The goal is what the owner wrote, often a paragraph: its first sentence is the title. */
export function splitGoal(goal: string): { title: string; line: string } {
  const flat = goal.replace(/\s+/g, ' ').trim().replace(/^From the owner: /, '').replace(/^\p{Ll}/u, (letter) => letter.toUpperCase());
  // "Correction: the button…" is not a title yet: a sentence that short goes on to the next stop.
  const end = [...flat.matchAll(/[.:;!?](?=\s|$)/g)].find((stop) => stop[0] === '.' ? stop.index > 8 : stop.index > 24)?.index ?? 0;
  let title = end > 0 ? flat.slice(0, end) : flat;
  if (title.length > TITLE_LENGTH) title = title.slice(0, title.lastIndexOf(' ', TITLE_LENGTH));
  if (!title) title = flat.slice(0, TITLE_LENGTH);
  const line = flat.slice(title.length).replace(/^[.:;!?\s]+/, '');
  return { title: title || 'Work without a goal', line };
}

const LIVE = new Set(['running', 'queued', 'pending', 'in_progress', 'awaiting_approval']);
export const runIsLive = (status: string): boolean => LIVE.has(status);

/** An order may be called like somebody who is always there, or like its reviewer: it stays an order. */
function namer(events: RunStreamEvent[]): (engineName: string) => string {
  const taken = new Set([COORDINATOR, CHECKS, YOU, 'reviewer']);
  for (const event of events) {
    const payload = record(event.payload);
    if (payload.type === 'review' || event.kind === 'review') taken.add(shortModel(text(payload.reviewer) || text(event.agent)));
  }
  return (name) => (taken.has(name) ? `${name} (order)` : name);
}

/** The name the engine gave to each task. Read from every event, so a playback never renames anybody. */
function namesOf(tasks: SwarmTask[], events: RunStreamEvent[], called: (name: string) => string): Map<string, string> {
  const names = new Map<string, string>();
  const waves: string[] = [];
  for (const event of events) {
    const payload = record(event.payload);
    if (event.kind === 'order_sent') names.set(text(payload.task_id), called(text(payload.name)));
    if (event.kind === 'task_dispatched') {
      const branch = /\/task-([^"\\/]+)/.exec(text(payload.summary))?.[1];
      if (branch) names.set(text(payload.task_id), called(branch));
    }
    if (payload.type === 'wave_started') waves.push(...list(payload.tasks).map(called).filter((name) => !waves.includes(name)));
  }
  // Runs from before orders were recorded: what is left pairs up in the order it was created.
  const free = waves.filter((name) => ![...names.values()].includes(name));
  for (const task of tasks) {
    if (!names.has(task.id)) names.set(task.id, free.shift() ?? `order-${tasks.indexOf(task) + 1}`);
  }
  return names;
}

function orderText(payload: Record<string, unknown>): string {
  const files = list(payload.files);
  const steps = list(payload.steps);
  const check = list(payload.check);
  return [
    text(payload.goal),
    files.length > 0 ? `**Only these files:** ${files.map((file) => `\`${file}\``).join(', ')}` : '',
    steps.map((step, index) => `${index + 1}. ${step}`).join('\n'),
    check.length > 0 ? `**Done when:**\n${check.map((item) => `- ${item}`).join('\n')}` : '',
  ].filter(Boolean).join('\n\n');
}

/**
 * The swarm after the first `upTo` events. Without `upTo` it is the swarm as it stands now, and what
 * the database says about a task that never reported back counts too.
 */
export function swarmScene(run: SwarmRun, tasks: SwarmTask[], events: RunStreamEvent[], upTo = events.length): SwarmScene {
  const sorted = [...tasks].sort((a, b) => a.created_at.localeCompare(b.created_at));
  const called = namer(events);
  const names = namesOf(sorted, events, called);
  const orders = new Map<string, SwarmOrder>();
  const reviewers = new Map<string, string>();
  const posts: SwarmPost[] = [];
  let outcome: SwarmScene['outcome'] = null;
  let checked = false;
  let finished = '';

  const orderOf = (name: string): SwarmOrder => {
    let order = orders.get(name);
    if (!order) {
      order = {
        name, title: name, state: 'waiting', attempts: 0, model: '', files: [], dependsOn: [], why: '',
        steps: [{ label: 'Handed in', state: 'todo' }, { label: 'Checked', state: 'todo' }, { label: 'Reviewed', state: 'todo' }],
      };
      orders.set(name, order);
    }
    return order;
  };
  for (const task of sorted) {
    const order = orderOf(names.get(task.id) ?? task.id);
    order.title = task.title;
    order.dependsOn = (task.depends_on ?? []).map((id) => names.get(id) ?? '').filter(Boolean);
  }
  const say = (event: number, from: string, to: string, said: string, tone: SwarmPost['tone'], order?: string): SwarmPost => {
    const post = { seq: posts.length + 1, at: events[event]?.created_at ?? run.startedAt, from, to, text: said, tone, order, event };
    posts.push(post);
    return post;
  };
  const recorded = new Set(events.filter((event) => event.kind === 'order_sent').map((event) => called(text(record(event.payload).name))));
  const handedIn = new Map<string, SwarmPost>();

  events.slice(0, upTo).forEach((event, index) => {
    const payload = record(event.payload);
    const type = event.kind === 'swarm_event' ? text(payload.type) : text(event.kind);
    const taskId = text(payload.task_id);
    const name = names.get(taskId) ?? called(taskId);

    if (type === 'order_sent') {
      const order = orderOf(called(text(payload.name)));
      order.title = text(payload.goal) || order.title;
      order.files = list(payload.files);
      order.model = shortModel(text(payload.worker));
      say(index, COORDINATOR, order.name, orderText(payload), 'say', order.name);
    } else if (type === 'wave_started') {
      for (const member of list(payload.tasks).map(called)) {
        const task = sorted.find((item) => names.get(item.id) === member);
        orderOf(member);
        if (task && !recorded.has(member)) say(index, COORDINATOR, member, [task.title, task.acceptance_criteria].filter(Boolean).join('\n\n'), 'say', member);
      }
    } else if (type === 'task_started') {
      const order = orderOf(name);
      order.attempts = typeof payload.attempt === 'number' ? payload.attempt : order.attempts + 1;
      order.state = 'working';
      // A new attempt starts clean: what was wrong with the last one is in the messages.
      order.why = '';
      for (const step of order.steps) step.state = 'todo';
      handedIn.delete(order.name);
      if (order.attempts > 1) say(index, order.name, COORDINATOR, `Trying again, attempt ${order.attempts}.`, 'warn', order.name);
    } else if (type === 'model_downgraded') {
      const order = orderOf(name);
      const to = shortModel(text(payload.to));
      const reviewing = order.steps[1].state !== 'todo';
      if (!reviewing) order.model = to;
      const reason = text(payload.reason) === 'silence' ? 'it did not answer' : text(payload.reason);
      say(index, COORDINATOR, order.name, `${reviewing ? 'Reviewer' : 'Model'} changed from \`${shortModel(text(payload.from)) || 'the default'}\` to \`${to}\`${reason ? `: ${reason}` : ''}`, 'warn', order.name);
    } else if (type === 'task_finished') {
      const order = orderOf(name);
      const good = payload.succeeded === true;
      order.steps[0].state = good ? 'ok' : 'fail';
      order.state = good ? 'checking' : 'failed';
      if (!good) order.why = text(payload.detail);
      handedIn.set(order.name, say(index, order.name, COORDINATOR, good ? 'Done, ready for the check.' : `Not done: ${text(payload.detail) || 'no reason given'}`, good ? 'ok' : 'fail', order.name));
    } else if (type === 'evidence') {
      const order = orderOf(name);
      const passed = payload.passed === true;
      const doubt = passed ? text(payload.unproven) : '';
      checked = true;
      order.steps[1].state = !passed ? 'fail' : doubt ? 'warn' : 'ok';
      order.why = passed ? doubt : 'The check failed';
      const ran = list(payload.commands).map((command) => `\`${command}\``).join(', ');
      say(index, CHECKS, order.name, [passed ? (doubt ? `Passes, but proves nothing: ${doubt}` : 'Passed.') : 'Failed.', doubt ? '' : ran].filter(Boolean).join(' '), !passed ? 'fail' : doubt ? 'warn' : 'ok', order.name);
    } else if (type === 'review') {
      const order = orderOf(name);
      const passed = payload.passed === true;
      const model = text(payload.reviewer) || text(event.agent);
      const reviewer = shortModel(model) || 'reviewer';
      reviewers.set(reviewer, model);
      const notes = list(payload.notes);
      order.steps[2].state = passed ? 'ok' : 'fail';
      // Approved, only a doubt about the check still stands.
      order.why = passed ? (order.steps[1].state === 'warn' ? order.why : '') : notes[0] ?? 'The review said no';
      say(index, reviewer, order.name, [passed ? 'Approved.' : payload.answered === false ? 'No verdict.' : 'Rejected.', ...notes].join('\n\n'), passed ? 'ok' : 'fail', order.name);
    } else if (type === 'task_dispatched') {
      const order = orderOf(name);
      const files = list(payload.changed_files);
      const good = text(payload.status) === 'done';
      if (files.length > 0) order.files = files;
      const model = list(payload.models).at(-1);
      if (model) order.model = shortModel(model);
      order.state = !good ? 'failed' : payload.unproven === true || order.steps[1].state === 'warn' ? 'unproven' : 'done';
      const known = handedIn.get(order.name);
      if (known && known.tone === 'ok' && files.length > 0) known.text = `Done, ready for the check.\n\nChanged: ${files.map((file) => `\`${file}\``).join(', ')}`;
      if (!known) handedIn.set(order.name, say(index, order.name, COORDINATOR, good ? 'Done.' : `Not done: ${text(payload.summary).replace(/^failed: /, '').split('; ')[0]}`, good ? 'ok' : 'fail', order.name));
      if (good && order.state === 'done') order.why = '';
      if (!good && !order.why) order.why = text(payload.summary).replace(/^failed: /, '').split('; ')[0] ?? '';
    } else if (type === 'integrated') {
      const conflicts = list(payload.conflicts);
      if (conflicts.length > 0) say(index, COORDINATOR, YOU, `The orders do not fit together: ${conflicts.join(', ')}`, 'fail');
    } else if (type === 'run_finished' || type === 'run_stopped') {
      finished = type === 'run_stopped' ? 'stopped' : text(payload.status) || 'done';
      const all = [...orders.values()];
      const done = all.filter((order) => order.state === 'done' || order.state === 'unproven').length;
      say(index, COORDINATOR, YOU, finished === 'stopped' ? 'Stopped.' : `${done} of ${all.length} ${all.length === 1 ? 'order' : 'orders'} accepted.`, finished === 'done' ? 'ok' : finished === 'stopped' ? 'warn' : 'fail');
    } else if (type.startsWith('work_') || type === 'cost_warning') {
      const line = runActivityLine(event);
      if (!line) return;
      const tone = line.tone === 'fail' ? 'fail' : line.tone === 'ok' ? 'ok' : 'warn';
      if (type.startsWith('work_')) outcome = { tone, title: line.title, detail: line.detail };
      say(index, COORDINATOR, YOU, [line.title, line.detail ?? ''].filter(Boolean).join('\n\n'), tone);
    }
  });

  const now = upTo >= events.length;
  const live = now && runIsLive(run.status) && !finished;
  if (now && !live) {
    for (const task of sorted) {
      const order = orderOf(names.get(task.id) ?? task.id);
      if (order.state !== 'waiting' && order.state !== 'working' && order.state !== 'checking') continue;
      order.state = task.status === 'done' ? 'done' : task.status === 'failed' ? 'failed' : 'stopped';
    }
  }

  const all = [...orders.values()];
  const said = (name: string): number => posts.filter((post) => post.from === name).length;
  const members: SwarmMember[] = [
    { name: COORDINATOR, role: 'Coordinator', state: live ? 'working' : 'idle', model: '', posts: said(COORDINATOR) },
    ...all.map((order): SwarmMember => ({ name: order.name, role: 'Worker', state: order.state, model: order.model, posts: said(order.name) })),
    ...(checked ? [{ name: CHECKS, role: 'Checks', state: 'idle', model: '', posts: said(CHECKS) } satisfies SwarmMember] : []),
    ...[...reviewers.keys()].map((name): SwarmMember => ({ name, role: 'Reviewer', state: 'idle', model: name, posts: said(name) })),
  ];
  const edges = new Map<string, SwarmEdge>();
  for (const { from, to } of posts) {
    const edge = edges.get(`${from}\n${to}`) ?? { from, to, count: 0 };
    edge.count += 1;
    edges.set(`${from}\n${to}`, edge);
  }
  return { ...splitGoal(run.goal), live, status: finished || run.status, orders: all, members, posts, edges: [...edges.values()], outcome };
}

export const acceptedOrders = (scene: SwarmScene): number => scene.orders.filter((order) => order.state === 'done' || order.state === 'unproven').length;

const TONES: Record<OrderState, string> = {
  waiting: 'Waiting', working: 'Working', checking: 'Being checked', done: 'Done', unproven: 'Done, not proven', failed: 'Not accepted', stopped: 'Stopped',
};
export const orderLabel = (state: SwarmMember['state']): string => (state === 'idle' ? 'Idle' : TONES[state]);

/** A face for each name, no two of a kind while there are kinds left: colours alone do not tell them apart. */
export function facesOf(names: string[], kindOf: (id: string) => string): Map<string, string> {
  const used = new Map<string, number>();
  return new Map(names.map((name) => {
    let best = name;
    for (let turn = 0; turn < 24; turn += 1) {
      const id = turn === 0 ? name : `${name}~${turn}`;
      if ((used.get(kindOf(id)) ?? 0) < (used.get(kindOf(best)) ?? 0)) best = id;
    }
    used.set(kindOf(best), (used.get(kindOf(best)) ?? 0) + 1);
    return [name, best];
  }));
}

/** Cells around the middle one, six to a ring, the corners first: they leave room for the names. */
export function hive(count: number): { x: number; y: number }[] {
  const out: { x: number; y: number }[] = [];
  const corners = [[-1, 0], [1, -1], [-1, 1], [1, 0], [0, -1], [0, 1]];
  for (let ring = 1; out.length < count; ring += 1) {
    const cells: [number, number][] = [];
    for (let q = -ring; q <= ring; q += 1) {
      for (let r = Math.max(-ring, -q - ring); r <= Math.min(ring, -q + ring); r += 1) {
        if (Math.max(Math.abs(q), Math.abs(r), Math.abs(q + r)) === ring) cells.push([q, r]);
      }
    }
    if (ring === 1) cells.splice(0, 6, ...(corners as [number, number][]));
    else cells.sort((a, b) => Math.abs(b[0]) - Math.abs(a[0]) || a[1] - b[1]);
    for (const [q, r] of cells) if (out.length < count) out.push({ x: q * 1.5, y: Math.sqrt(3) * (r + q / 2) });
  }
  return out;
}
