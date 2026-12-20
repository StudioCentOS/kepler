import { useEffect, useMemo, useRef } from 'react';
import type { Agent, AgentRun, EngineeringVertical, Project, Repository, Task } from '../../../shared/commandCenter';
import { agentNews, agentRows, type AgentRow, type AgentState } from './agentStatus';
import { useLiveSessions } from './useLiveSessions';

export function useAgentRows(
  tasks: Task[],
  projects: Project[],
  repositories: Repository[],
  verticals: EngineeringVertical[],
  runs: AgentRun[],
  agents: Agent[],
): AgentRow[] {
  const sessions = useLiveSessions();
  return useMemo(
    () => agentRows(sessions, tasks, projects, repositories, verticals, Date.now(), { runs, agents }),
    [sessions, tasks, projects, repositories, verticals, runs, agents],
  );
}

/** Like Herdr: a message when an agent starts waiting or finishes, and the count in the tab title. */
export function useAgentAlerts(rows: AgentRow[], onToast: (message: string) => void): void {
  const before = useRef(new Map<string, AgentState>());
  const title = useRef(document.title);
  useEffect(() => {
    const [first, ...rest] = agentNews(before.current, rows);
    if (first) {
      const what = first.state === 'waiting' ? 'is waiting for you' : 'has finished';
      const label = first.detail.trim() || first.name;
      onToast(`${label.length > 64 ? `${label.slice(0, 63)}…` : label} ${what}${rest.length ? `, and ${rest.length} more` : ''}`);
    }
    before.current = new Map(rows.map((row) => [row.key, row.state]));
    const waiting = rows.filter((row) => row.state === 'waiting').length;
    document.title = waiting ? `(${waiting}) ${title.current}` : title.current;
  }, [rows, onToast]);
}
