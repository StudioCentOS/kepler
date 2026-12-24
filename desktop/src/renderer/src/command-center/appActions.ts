// Changes to the app that the Orchestrator proposes with `ACTION: {…}` lines. When the owner asked for
// them in chat they run directly, through the same calls as the buttons; only human-first automations wait
// for the owner's confirmation. Automations that are not human-first launch through the Orchestrator so the
// CEO can judge and check every run.
import type { EngineeringVertical, Project, TaskStatus, TeamAssignableAgent } from '../../../shared/commandCenter';
import { api, ApiError } from './apiClient';
import { addShapes, readElements, readRows, type BoardShape } from './boardModel';
import { requestPage, requestTheme } from './appRequests';
import { installFromMarket } from './marketInstall';
import { installLine, startsWith } from './installSummary';
import { placeOf } from './place';
import { buildTeam, leadOf, readShelf, ticksOf } from './teamBuild';
import { teamMembers } from './teamChoice';

export type AppAction =
  | { do: 'create_project'; name: string; folder?: string; agents: string[]; reviewer?: string; purpose?: string }
  | { do: 'set_team'; project: string; agents: string[]; reviewer?: string }
  | { do: 'add_note'; project: string; for: string; title: string; text: string }
  | { do: 'add_task'; project: string; title: string; text?: string; agent?: string; goal?: string; priority?: 'critical' | 'high' | 'medium' | 'low' }
  | { do: 'launch' }
  | { do: 'move_task'; project: string; title: string; status: TaskStatus }
  | { do: 'delete_task'; project: string; title: string }
  | { do: 'add_goal'; project: string; title: string; text?: string }
  | { do: 'add_automation'; project: string; name: string; prompt: string; daily?: string; every_minutes?: number; human_first?: boolean }
  | { do: 'draw'; project: string; shapes: BoardShape[] }
  | { do: 'edit_project'; project: string; name?: string; archived?: boolean; branch?: string }
  | { do: 'edit_note'; project: string; title: string; text?: string; add?: string }
  | { do: 'set_automation'; project: string; name: string; paused: boolean }
  | { do: 'delete_automation'; project: string; name: string }
  | { do: 'set_theme'; theme: 'dark' | 'light' }
  | { do: 'install'; name: string }
  | { do: 'equip_agent'; agent: string; give: string[]; take: string[] }
  | { do: 'open_page'; page: string; search?: string };

// A team set-up is one team change plus a note for the project and one per agent: a dozen or more.
const MAX_ACTIONS = 40;
const MAX_SHAPES = 60;
const DEFAULT_BUDGET_CENTS = 5000;
const TASK_STATUSES: readonly TaskStatus[] = ['backlog', 'todo', 'in_progress', 'in_review', 'blocked', 'done'];
const SHAPE_KINDS: ReadonlyArray<BoardShape['kind']> = ['box', 'ellipse', 'diamond', 'note', 'section', 'text', 'arrow', 'table'];

function shapes(value: unknown): BoardShape[] {
  if (!Array.isArray(value)) return [];
  return value.slice(0, MAX_SHAPES).flatMap((raw: Record<string, unknown> | null): BoardShape[] => {
    const kind = raw?.kind as BoardShape['kind'];
    if (!raw || !SHAPE_KINDS.includes(kind)) return [];
    const size = (key: string): number | undefined => (typeof raw[key] === 'number' && Number.isFinite(raw[key]) ? (raw[key] as number) : undefined);
    const word = (key: string): string | undefined => text(raw[key], 500) || undefined;
    return [{ kind, id: word('id'), text: word('text'), color: word('color'), from: word('from'), to: word('to'), x: size('x'), y: size('y'), w: size('w'), h: size('h'), ...(kind === 'table' ? { rows: readRows(raw.rows) } : {}) }];
  });
}

const text = (value: unknown, max = 4000): string => (typeof value === 'string' ? value.trim().slice(0, max) : '');
const names = (value: unknown): string[] => (Array.isArray(value) ? value.map((item) => text(item, 100)).filter(Boolean) : []);

/** One line of JSON as a known action, or null: anything else stays plain text. */
export function readAction(json: string): AppAction | null {
  let raw: Record<string, unknown>;
  try {
    raw = JSON.parse(json) as Record<string, unknown>;
  } catch {
    return null;
  }
  if (!raw || typeof raw !== 'object') return null;
  const project = text(raw.project, 100);
  const reviewer = text(raw.reviewer, 100) || undefined;
  switch (raw.do) {
    case 'create_project': {
      const name = text(raw.name, 100);
      return name.length >= 2
        ? { do: 'create_project', name, folder: text(raw.folder, 500) || undefined, agents: names(raw.agents), reviewer, purpose: text(raw.purpose, 1000) || undefined }
        : null;
    }
    case 'set_team':
      return project && names(raw.agents).length > 0 ? { do: 'set_team', project, agents: names(raw.agents), reviewer } : null;
    case 'add_task': {
      const title = text(raw.title, 200);
      const priority = ['critical', 'high', 'medium', 'low'].find((p) => p === raw.priority) as 'critical' | 'high' | 'medium' | 'low' | undefined;
      return project && title
        ? { do: 'add_task', project, title, text: text(raw.text) || undefined, agent: text(raw.agent, 100) || undefined, goal: text(raw.goal, 200) || undefined, priority }
        : null;
    }
    case 'launch':
      return { do: 'launch' };
    case 'move_task': {
      const title = text(raw.title, 200);
      const status = TASK_STATUSES.find((value) => value === raw.status);
      return project && title && status ? { do: 'move_task', project, title, status } : null;
    }
    case 'delete_task': {
      const title = text(raw.title, 200);
      return project && title ? { do: 'delete_task', project, title } : null;
    }
    case 'add_goal': {
      const title = text(raw.title, 200);
      return project && title ? { do: 'add_goal', project, title, text: text(raw.text) || undefined } : null;
    }
    case 'add_note': {
      const note = { for: text(raw.for, 100) || 'project', title: text(raw.title, 200), text: text(raw.text) };
      return project && note.title && note.text ? { do: 'add_note', project, ...note } : null;
    }
    case 'add_automation': {
      const name = text(raw.name, 80);
      const prompt = text(raw.prompt);
      const daily = /^([01]?\d|2[0-3]):[0-5]\d$/.test(text(raw.daily)) ? text(raw.daily) : undefined;
      const every = Number(raw.every_minutes);
      const human_first = raw.human_first === true || raw.humanFirst === true ? true : undefined;
      return project && name && prompt
        ? { do: 'add_automation', project, name, prompt, daily, every_minutes: Number.isInteger(every) && every >= 15 && every <= 10080 ? every : undefined, ...(human_first ? { human_first } : {}) }
        : null;
    }
    case 'draw': {
      const drawn = shapes(raw.shapes);
      return project && drawn.length > 0 ? { do: 'draw', project, shapes: drawn } : null;
    }
    case 'edit_project': {
      const name = text(raw.name, 100) || undefined;
      const branch = text(raw.branch, 200) || undefined;
      const archived = typeof raw.archived === 'boolean' ? raw.archived : undefined;
      return project && (name || branch || archived !== undefined) ? { do: 'edit_project', project, name, branch, archived } : null;
    }
    case 'edit_note': {
      const title = text(raw.title, 200);
      const change = { text: text(raw.text) || undefined, add: text(raw.add) || undefined };
      return project && title && (change.text || change.add) ? { do: 'edit_note', project, title, ...change } : null;
    }
    case 'set_automation': {
      const name = text(raw.name, 80);
      return project && name && typeof raw.paused === 'boolean' ? { do: 'set_automation', project, name, paused: raw.paused } : null;
    }
    case 'delete_automation': {
      const name = text(raw.name, 80);
      return project && name ? { do: 'delete_automation', project, name } : null;
    }
    case 'set_theme':
      return raw.theme === 'dark' || raw.theme === 'light' ? { do: 'set_theme', theme: raw.theme } : null;
    case 'install': {
      const name = text(raw.name, 120);
      return name ? { do: 'install', name } : null;
    }
    case 'equip_agent': {
      const agent = text(raw.agent, 100);
      const [give, take] = [names(raw.give), names(raw.take)];
      return agent && give.length + take.length > 0 ? { do: 'equip_agent', agent, give, take } : null;
    }
    case 'open_page': {
      const page = text(raw.page, 40).toLowerCase();
      return placeOf(`#${page}`) ? { do: 'open_page', page, search: text(raw.search, 100) || undefined } : null;
    }
    default:
      return null;
  }
}

/**
 * Actions the server runs for every client (stop, merge, discard, approve, reject). The window never runs
 * them, so a line for one is dropped from the text without becoming an action here: its card comes from
 * the turn's own events.
 */
const SERVER_KINDS: readonly string[] = [
  'stop_workers',
  'tell_lead',
  'ask_owner',
  'merge_branch',
  'discard_branch',
  'approve',
  'reject',
  'session_start',
  'session_send',
  'session_read',
  'session_key',
  'session_stop',
];

function isServerAction(json: string): boolean {
  try {
    return SERVER_KINDS.includes((JSON.parse(json) as { do?: unknown }).do as string);
  } catch {
    return false;
  }
}

/** Takes the action lines out of an answer. Lines inside a code fence are only text. */
export function splitActions(answer: string): { body: string; actions: AppAction[]; skipped: number } {
  const actions: AppAction[] = [];
  const body: string[] = [];
  let skipped = 0;
  let fenced = false;
  for (const line of answer.split('\n')) {
    if (line.trimStart().startsWith('```')) fenced = !fenced;
    const match = fenced ? null : /^\s*(?:[-*]\s+)?`?ACTION:\s*(\{.*\})`?\s*$/.exec(line);
    if (match && isServerAction(match[1]!)) continue;
    // Some models write the launch without its JSON. The plan has its own button, or started by itself.
    if (!fenced && /^\s*`?ACTION:\s*launch`?\s*$/.test(line)) continue;
    const action = match ? readAction(match[1]!) : null;
    if (action && actions.length < MAX_ACTIONS) actions.push(action);
    // A valid action past the limit is counted, never left in the answer as raw JSON.
    else if (action) skipped += 1;
    else body.push(line);
  }
  return { body: body.join('\n').trimEnd(), actions, skipped };
}

/** One short line for a list of changes: what happens, without the long text a note or an automation carries. */
export function summarizeAction(action: AppAction): string {
  switch (action.do) {
    case 'add_note':
      return `Note for ${action.for} in ${action.project}: “${action.title}”`;
    case 'add_automation':
      return `Automation ${action.name} in ${action.project}`;
    case 'add_task':
      return `Card in ${action.project}: “${action.title}”${action.agent ? ` for ${action.agent}` : ''}`;
    case 'launch':
      return 'Workers started on the plan';
    case 'move_task':
      return `Card in ${action.project}: “${action.title}” moved to ${action.status.replace('_', ' ')}`;
    case 'delete_task':
      return `Card in ${action.project}: “${action.title}” deleted`;
    case 'add_goal':
      return `Goal in ${action.project}: “${action.title}”`;
    case 'edit_note':
      return `Note in ${action.project}: “${action.title}” ${action.text ? 'rewritten' : 'extended'}`;
    default:
      return describeAction(action);
  }
}

/** The long text behind a short line, when there is any. */
export function actionDetail(action: AppAction): string {
  if (action.do === 'add_note') return action.text;
  if ((action.do === 'add_task' || action.do === 'add_goal') && action.text) return action.text;
  if (action.do === 'edit_note') return action.text ?? action.add ?? '';
  if (action.do === 'add_automation') return action.prompt;
  return '';
}

/** An answer that just arrived runs its changes; one opened later, here or on another device, waits for a click so nothing is made twice. */
export function isFreshTurn(createdAt: string, now: number = Date.now()): boolean {
  const at = Date.parse(createdAt);
  return Number.isFinite(at) && now - at < 5 * 60 * 1000;
}

/** What the owner reads before confirming: every name and the folder, nothing hidden. */
export function describeAction(action: AppAction): string {
  const team = (agents: string[], reviewer?: string): string => `${agents.join(', ')}${reviewer ? `, reviewed by ${reviewer}` : ''}`;
  switch (action.do) {
    case 'draw': {
      const words = action.shapes.map((shape) => shape.text).filter(Boolean);
      return `Draw on the whiteboard of ${action.project}, ${action.shapes.length} shapes: ${words.join(', ')}`;
    }
    case 'create_project':
      return `Create the project ${action.name}${action.folder ? ` from ${action.folder}` : ''} with ${action.agents.length > 0 ? team(action.agents, action.reviewer) : 'the team Kepler chooses'}`;
    case 'set_team':
      return `Set the team of ${action.project}: ${team(action.agents, action.reviewer)}`;
    case 'add_note':
      return `Add a draft note to the Brain of ${action.project} (${action.for}): “${action.title}”. ${action.text}`;
    case 'add_task':
      return `Add the card “${action.title}” to the Task board of ${action.project}${action.agent ? `, for ${action.agent}` : ''}${action.goal ? `, under the goal “${action.goal}”` : ''}`;
    case 'launch':
      return 'Start the workers of this plan';
    case 'move_task':
      return `Move the card “${action.title}” of ${action.project} to ${action.status.replace('_', ' ')}`;
    case 'delete_task':
      return `Delete the card “${action.title}” from the Task board of ${action.project}`;
    case 'add_goal':
      return `Add the goal “${action.title}” to ${action.project}`;
    case 'edit_project': {
      const changes = [
        action.name && `call it ${action.name}`,
        action.branch && `work on the branch ${action.branch}`,
        action.archived !== undefined && (action.archived ? 'move it to the archive' : 'take it out of the archive'),
      ].filter(Boolean);
      return `Project ${action.project}: ${changes.join(', ')}`;
    }
    case 'edit_note':
      return `${action.text ? 'Rewrite' : 'Add to'} the note “${action.title}” of ${action.project}. ${action.text ?? action.add}`;
    case 'set_automation':
      return `${action.paused ? 'Pause' : 'Resume'} the automation ${action.name} of ${action.project}`;
    case 'delete_automation':
      return `Delete the automation ${action.name} of ${action.project}`;
    case 'set_theme':
      return `Use the ${action.theme} theme`;
    case 'install':
      return `Install ${action.name} from the Market. ${installLine(action.name)}`;
    case 'equip_agent':
      return [action.give.length > 0 && `Give ${action.give.join(', ')} to ${action.agent}`, action.take.length > 0 && `Take ${action.take.join(', ')} from ${action.agent}`]
        .filter(Boolean)
        .join('. ');
    case 'open_page':
      return `Open ${action.page[0]!.toUpperCase()}${action.page.slice(1)}${action.search ? `, searching “${action.search}”` : ''}`;
    case 'add_automation': {
      const when = action.daily ? `every day at ${action.daily}` : action.every_minutes ? `every ${action.every_minutes} minutes` : 'when you press Run';
      return `Add the automation ${action.name} to ${action.project}, ${when}${action.human_first ? ' (human-first, waits for your confirmation)' : ' (runs through the Orchestrator)'}: ${action.prompt}`;
    }
  }
}

const same = (a: string, b: string): boolean => a.trim().toLowerCase() === b.trim().toLowerCase();

/** A human-first automation, an install and what is deleted wait for the owner's confirmation click; everything else runs directly. */
export function needsConfirmation(action: AppAction): boolean {
  return (action.do === 'add_automation' && action.human_first === true) || action.do === 'install' || action.do === 'delete_task' || action.do === 'delete_automation';
}

async function saveTeam(projectId: string, agents: string[], reviewer: string | undefined, verticals: EngineeringVertical[]): Promise<void> {
  const current = await api.getProjectTeam(projectId); // Creates the project on the control plane the first time.
  const all: TeamAssignableAgent[] = (await api.getOrganisationAgents()).agents.filter((agent) => agent.enabled);
  const id = (name: string): string => {
    const found = all.find((agent) => same(agent.name, name));
    if (!found) throw new Error(`There is no agent called ${name}.`);
    return found.id;
  };
  const choice = { leadId: id('Orchestrator'), workerIds: agents.map(id), reviewerId: reviewer ? id(reviewer) : '' };
  // An agent that stays in the team keeps its budget; a new one starts with the same default the first team got.
  const budgetOf = new Map(current.members.map((member) => [member.agent_id, member.budget_limit_cents]));
  const members = teamMembers(choice, all, verticals, current.members).map((member) => ({
    ...member,
    budget_limit_cents: budgetOf.has(member.agent_id) ? (budgetOf.get(member.agent_id) ?? null) : member.role === 'coordinator' ? null : DEFAULT_BUDGET_CENTS,
  }));
  await api.updateProjectTeam(projectId, { members, note: 'Asked to the Orchestrator' });
}

/** Nobody named the agents: Kepler chooses them, with their skills and plugins. */
async function kepler(project: Project, purpose: string, folder: string | undefined, verticals: EngineeringVertical[]): Promise<void> {
  const shelf = await readShelf();
  const here = folder?.startsWith('/') ? folder : '';
  const { choice, loadouts } = ticksOf(await api.proposeTeam({ name: project.name, purpose, folder: here }), leadOf(shelf.agents));
  const { members } = await api.getProjectTeam(project.id);
  await buildTeam(project, choice, loadouts, shelf, verticals, members, 'Chosen by Kepler');
}

/** Gives an agent skills, plugins and tool servers of the workspace by name, or takes them back. */
async function equipAgent(name: string, give: string[], take: string[]): Promise<void> {
  const [{ agents }, governor, store, tools] = await Promise.all([api.getOrganisationAgents(), api.getGovernorSummary(), api.getStorePlugins(), api.getStoreMcpServers()]);
  const agent = agents.find((item) => same(item.name, name));
  if (!agent) throw new Error(`There is no agent called ${name}.`);
  const has = { skills: new Set(agent.assigned_skill_slugs), plugins: new Set(agent.assigned_plugin_ids), servers: new Set(agent.assigned_mcp_server_ids) };
  const find = (wanted: string): { of: Set<string>; id: string } => {
    const skill = governor.skills.find((item) => item.trustStatus === 'approved' && (same(item.name, wanted) || same(item.slug, wanted)));
    if (skill) return { of: has.skills, id: skill.slug };
    const plugin = store.plugins.find((item) => same(item.name, wanted));
    if (plugin?.notConnected) throw new Error(`${plugin.name} is not connected yet. ${plugin.notConnected}`);
    if (plugin) return { of: has.plugins, id: plugin.id };
    const server = tools.servers.find((item) => same(item.name, wanted));
    if (server) return { of: has.servers, id: server.id };
    throw new Error(`${wanted} is not installed, or waits for your review.`);
  };
  // Every name is found before anything changes: half a change would be told as a whole one.
  const [given, taken] = [give.map(find), take.map(find)];
  given.forEach(({ of, id }) => of.add(id));
  taken.forEach(({ of, id }) => of.delete(id));
  await api.updateAgent(agent.id, { assignedSkillSlugs: [...has.skills], assignedPluginIds: [...has.plugins], assignedMcpServerIds: [...has.servers] });
}

/** The programs and addresses that start with the agent once it has what it is given. Not read: it says so, and the owner still decides. */
export async function whatStarts(action: AppAction): Promise<string[]> {
  if (action.do !== 'equip_agent' || action.give.length === 0) return [];
  try {
    const [store, tools] = await Promise.all([api.getStorePlugins(), api.getStoreMcpServers()]);
    const lines = startsWith(action.give, tools.servers, store.plugins);
    return lines.length > 0 ? [`From then on this starts each time ${action.agent} works, with the permissions of your account.`, ...lines] : [];
  } catch {
    return [`Kepler could not read what starts when ${action.agent} has it.`];
  }
}

/** Runs one owner-authorized action. Returns the project it touched. */
export async function runAction(action: AppAction, projects: Project[], verticals: EngineeringVertical[]): Promise<string> {
  const find = (name: string): Project | undefined => projects.find((project) => same(project.name, name));
  if (action.do === 'create_project') {
    if (find(action.name)) throw new Error(`The project ${action.name} already exists.`);
    const { project } = await api.createProject({ name: action.name, environment: 'development' });
    if (action.agents.length > 0) await saveTeam(project.id, action.agents, action.reviewer, verticals);
    else await kepler(project, action.purpose ?? '', action.folder, verticals);
    if (action.folder && /^(https:\/\/|git@)/.test(action.folder)) await api.cloneGitHubWorkspace(action.folder, project.id);
    else if (action.folder) await api.attachLocalRepository({ projectId: project.id, localPath: action.folder });
    return project.id;
  }

  // Starting the workers belongs to the plan card, which has the orders; here there is nothing to do.
  if (action.do === 'launch') return '';
  if (action.do === 'set_theme') {
    requestTheme(action.theme);
    return '';
  }
  if (action.do === 'install') {
    // Only what ships with Kepler: a program somebody published is chosen by the owner on the page.
    const { items } = await api.searchOfficialMarketplace({ q: action.name, live: false });
    const found = items.filter((item) => same(item.name, action.name));
    if (found.length !== 1) throw new Error(`${action.name} is not in Kepler's own catalogue. Choose it in the Market.`);
    await installFromMarket(found[0]!);
    return '';
  }
  if (action.do === 'equip_agent') {
    await equipAgent(action.agent, action.give, action.take);
    return '';
  }
  if (action.do === 'open_page') {
    requestPage(placeOf(`#${action.page}`)!, action.search);
    return '';
  }
  // A project made by an earlier action of the same answer is not in the list yet.
  const project = find(action.project) ?? (await api.getProjects()).projects.find((item) => same(item.name, action.project));
  if (!project) throw new Error(`There is no project called ${action.project}.`);
  if (action.do === 'draw') {
    const write = async (): Promise<void> => {
      const board = await api.getBoard(project.id);
      const elements = addShapes(readElements(board.content), action.shapes);
      await api.saveBoard(project.id, { content: { elements }, version: board.version });
    };
    // Someone drawing at the same moment: read again and add to what is there now.
    await write().catch((err: unknown) => (err instanceof ApiError && err.status === 409 ? write() : Promise.reject(err)));
  } else if (action.do === 'set_team') {
    await saveTeam(project.id, action.agents, action.reviewer, verticals);
  } else if (action.do === 'add_goal') {
    const goals = (await api.getGoals(project.id)).goals;
    if (!goals.some((goal) => same(goal.title, action.title))) await api.createGoal({ projectId: project.id, title: action.title, description: action.text });
  } else if (action.do === 'add_task') {
    const agent = action.agent ? (await api.getBrainNotes(project.id)).agents.find((item) => same(item.name, action.agent!)) : undefined;
    if (action.agent && !agent) throw new Error(`${action.agent} is not in the team of ${project.name}.`);
    const goal = action.goal ? (await api.getGoals(project.id)).goals.find((item) => same(item.title, action.goal!)) : undefined;
    if (action.goal && !goal) throw new Error(`There is no goal called ${action.goal} in ${project.name}.`);
    // The same answer opened twice must not put the same card twice.
    const held = (await api.getTasks()).tasks.some((task) => task.projectId === project.id && same(task.title, action.title));
    if (!held) {
      await api.createTask({ projectId: project.id, title: action.title, description: action.text ?? '', status: 'todo', priority: action.priority ?? 'medium', assigneeAgentId: agent?.id, goalId: goal?.id });
    }
  } else if (action.do === 'move_task' || action.do === 'delete_task') {
    const cards = (await api.getTasks()).tasks.filter((task) => task.projectId === project.id && same(task.title, action.title));
    if (cards.length === 0) throw new Error(`There is no card called ${action.title} in ${project.name}.`);
    // Two cards with the same title: touching one by guess could change the wrong one.
    if (cards.length > 1) throw new Error(`${cards.length} cards in ${project.name} are called ${action.title}. Use the board.`);
    if (action.do === 'move_task') await api.updateTask(cards[0]!.id, { status: action.status });
    else await api.deleteTask(cards[0]!.id);
  } else if (action.do === 'edit_project') {
    if (action.name && !same(action.name, project.name) && find(action.name)) throw new Error(`The project ${action.name} already exists.`);
    await api.updateProject(project.id, {
      ...(action.name ? { name: action.name } : {}),
      ...(action.branch ? { workBranch: action.branch } : {}),
      ...(action.archived === undefined ? {} : { status: action.archived ? 'archived' : 'active' }),
    });
    // An archived project is not the one to go on working in.
    if (action.archived) return '';
  } else if (action.do === 'edit_note') {
    const notes = (await api.getBrainNotes(project.id)).notes.filter((note) => same(note.title, action.title));
    if (notes.length === 0) throw new Error(`There is no note called ${action.title} in ${project.name}.`);
    if (notes.length > 1) throw new Error(`${notes.length} notes in ${project.name} are called ${action.title}. Use the Brain.`);
    const held = notes[0]!;
    // The same answer opened twice must not add the same words twice.
    if (action.text || !held.content.includes(action.add!)) {
      await api.updateBrainNote(project.id, held.id, { content: action.text ?? `${held.content.trimEnd()}\n\n${action.add}` });
    }
  } else if (action.do === 'set_automation' || action.do === 'delete_automation') {
    const routines = (await api.getRoutines()).routines.filter((routine) => routine.projectId === project.id && same(routine.name, action.name));
    if (routines.length === 0) throw new Error(`There is no automation called ${action.name} in ${project.name}.`);
    if (routines.length > 1) throw new Error(`${routines.length} automations in ${project.name} are called ${action.name}. Use the Automations page.`);
    if (action.do === 'set_automation') await api.updateRoutine(routines[0]!.id, { paused: action.paused });
    else await api.deleteRoutine(routines[0]!.id);
  } else if (action.do === 'add_note') {
    const scope = same(action.for, 'project') ? 'project' : same(action.for, 'team') ? 'team' : 'agent';
    const agent = scope === 'agent' ? (await api.getBrainNotes(project.id)).agents.find((item) => same(item.name, action.for)) : undefined;
    if (scope === 'agent' && !agent) throw new Error(`${action.for} is not in the team of ${project.name}.`);
    // The same answer opened twice must not write the same note twice.
    const held = await api.getBrainNotes(project.id);
    const already = held.notes.some(
      (note) => same(note.title, action.title) && note.scope === scope && (scope !== 'agent' || note.scopeId === agent?.id),
    );
    if (!already) await api.createBrainNote(project.id, { scope, agentId: agent?.id, kind: 'context', title: action.title, content: action.text });
  } else {
    const [hour, minute] = (action.daily ?? '').split(':').map(Number);
    const trigger = action.daily
      ? { kind: 'daily', hour, minute }
      : action.every_minutes
        ? { kind: 'every', minutes: action.every_minutes }
        : { kind: 'manual' };
    await api.createRoutine({ projectId: project.id, name: action.name, prompt: action.prompt, trigger, autoLaunch: !action.human_first, maxLaunchesPerDay: 3 });
  }
  return project.id;
}
