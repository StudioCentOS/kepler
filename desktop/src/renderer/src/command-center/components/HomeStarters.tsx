import type { ReactElement } from 'react';
import { Bug, Compass, Eye, Sparkles, type LucideIcon } from 'lucide-react';
import type { AgentRow } from '../agentStatus';

export interface Starter {
  id: string;
  title: string;
  hint: string;
  /** What lands in the composer. The person can still edit it before sending. */
  prompt: string;
  icon: LucideIcon;
}

/** Four things most people come to a project for. Each one is a sentence the Orchestrator can plan. */
export const STARTERS: readonly Starter[] = [
  {
    id: 'fix',
    title: 'Fix what is failing',
    hint: 'Run the checks, find the red ones, fix them.',
    prompt: 'Run the tests and checks of this project, find what is failing and fix it. Tell me what you changed.',
    icon: Bug,
  },
  {
    id: 'review',
    title: 'Review the last changes',
    hint: 'A strict second look. Nothing is edited.',
    prompt: 'Review the last commits of this branch like a strict reviewer: bugs first, then risks, then style. Do not change any file.',
    icon: Eye,
  },
  {
    id: 'feature',
    title: 'Add a feature',
    hint: 'Say what you want, get a plan to approve.',
    prompt: 'I want to add: ',
    icon: Sparkles,
  },
  {
    id: 'explain',
    title: 'Explain this project',
    hint: 'How it is built and where to start.',
    prompt: 'Explain how this project is built: the main parts, how to run and test it, and where a new person should start. Do not change any file.',
    icon: Compass,
  },
];

/** Up to the rows that are doing something right now, most urgent first. */
export function liveRows(rows: readonly AgentRow[], limit = 3): AgentRow[] {
  const rank = (row: AgentRow): number => (row.state === 'needs_you' ? 0 : row.state === 'working' ? 1 : 2);
  return rows
    .filter((row) => row.state === 'needs_you' || row.state === 'working')
    .sort((a, b) => rank(a) - rank(b) || b.at.localeCompare(a.at))
    .slice(0, limit);
}

/** «2 need you · 1 working», or just «1 working». */
export function workingSummary(working: number, waiting: number): string {
  const parts = [waiting > 0 ? `${waiting} ${waiting === 1 ? 'needs' : 'need'} you` : '', working > 0 ? `${working} working` : ''];
  return parts.filter(Boolean).join(' · ');
}

/** The words next to a project in the left list, or nothing when it is quiet. */
export function projectLiveText(rows: readonly AgentRow[], projectId: string): string {
  if (!projectId) return '';
  const mine = rows.filter((row) => row.projectId === projectId);
  return workingSummary(
    mine.filter((row) => row.state === 'working').length,
    mine.filter((row) => row.state === 'needs_you').length,
  );
}

/** What it is doing comes first; the model or agent name is only a fallback. */
export function workLabel(row: AgentRow): string {
  return row.detail.trim() || row.name;
}

export function HomeStarters({ onPick }: { onPick: (prompt: string) => void }): ReactElement {
  return (
    <div className="kp-starters" role="group" aria-label="Ways to start">
      {STARTERS.map((starter, index) => (
        <button
          key={starter.id}
          type="button"
          className="kp-starter"
          style={{ ['--kp-i' as string]: index }}
          onClick={() => onPick(starter.prompt)}
        >
          <span className="kp-starter-icon" aria-hidden="true"><starter.icon size={16} /></span>
          <span className="kp-starter-title">{starter.title}</span>
          <span className="kp-starter-hint">{starter.hint}</span>
        </button>
      ))}
    </div>
  );
}

/** What is running now, on the first screen, so the page never looks idle when it is not. */
export function WorkingNow({ rows, working, waiting, onOpen }: { rows: readonly AgentRow[]; working: number; waiting: number; onOpen: () => void }): ReactElement | null {
  if (rows.length === 0) return null;
  return (
    <button type="button" className={`kp-working-now${waiting > 0 ? ' is-waiting' : ''}`} onClick={onOpen}>
      <span className="kp-working-dot" aria-hidden="true" />
      <span className="kp-working-count">{workingSummary(working, waiting)}</span>
      <span className="kp-working-list">
        {rows.map(workLabel).join('  ·  ')}
      </span>
    </button>
  );
}
