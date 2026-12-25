// One list of who works, who waits for the owner and what is finished: the agents of Kepler and those in terminals.
import type { Project } from '../../../shared/commandCenter';
import type { AgentTerminal } from '../../../shared/terminals';
import type { AgentRow, AttentionState } from './agentStatus';

export interface NowItem {
  key: string;
  state: AttentionState;
  title: string;
  /** Where it is: the project, or the folder and the machine. */
  where: string;
  terminal?: AgentTerminal;
  row?: AgentRow;
}

/** The project that lives where this terminal is: the same machine, and its folder or one inside it. */
export function projectOf(terminal: AgentTerminal, projects: Project[]): Project | undefined {
  const cut = terminal.id.lastIndexOf('/');
  const machine = cut < 0 ? '' : terminal.id.slice(0, cut);
  const inside = (project: Project): boolean => {
    const home = project.homeFolder?.replace(/\/+$/, '');
    const at = terminal.folder;
    return Boolean(home && at) && (project.homeMachine ?? '') === machine && (at === home || at!.startsWith(`${home}/`));
  };
  // The nearest folder wins, when one project lives inside another.
  return projects.filter(inside).sort((a, b) => b.homeFolder!.length - a.homeFolder!.length)[0];
}

/** A program asking something, or stopped by an error, waits for a person. */
export function terminalState(status: string | null): AttentionState {
  switch (status) {
    case 'blocked':
    case 'error':
      return 'needs_you';
    case 'working':
      return 'working';
    case 'done':
      return 'done';
    default:
      return 'idle';
  }
}

export function nowItems(rows: AgentRow[], terminals: AgentTerminal[], projects: Project[]): NowItem[] {
  const fromTerminals = terminals.map((terminal): NowItem => {
    const machine = terminal.id.includes('/') ? terminal.id.slice(0, terminal.id.lastIndexOf('/')) : '';
    const folder = terminal.folder?.split('/').filter(Boolean).at(-1) ?? '';
    const title = terminal.name || terminal.place?.split(' / ')[0] || folder || terminal.id;
    const project = projectOf(terminal, projects)?.name;
    const where = [project ?? (folder === title ? '' : folder), machine].filter(Boolean).join(' on ');
    return { key: `terminal:${terminal.id}`, state: terminalState(terminal.status), title, where: where || terminal.id, terminal };
  });
  const fromKepler = rows.map((row): NowItem => ({
    key: row.key,
    state: row.state,
    title: row.detail.trim() || row.name,
    where: [row.name, projects.find((project) => project.id === row.projectId)?.name].filter(Boolean).join(', '),
    row,
  }));
  return [...fromKepler, ...fromTerminals];
}
