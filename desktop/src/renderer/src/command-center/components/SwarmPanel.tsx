import type { ReactElement, ReactNode } from 'react';
import type { Project } from '../../../../shared/commandCenter';
import { ATTENTION_STATES, attentionLabel, type AgentRow, type AttentionState } from '../agentStatus';
import { projectColor } from '../projectColor';
import { askToOpenSession } from '../useLiveSessions';
import { AgentFace } from './AgentFace';
import { AttentionGlyph } from './AttentionBadge';

interface SwarmPanelProps {
  rows: AgentRow[];
  projects: Project[];
  onOpenAgents: () => void;
  onOpenBoard: () => void;
  /** The swarm of a run, for the rows that are one. */
  onOpenRun?: (runId: string) => void;
  /** Sections that bring their own data, such as TeamSwarm's noticeboard. */
  children?: ReactNode;
}

/** The three states that matter at a glance; the rest are listed but not counted in the header. */
const HEADLINE: ReadonlyArray<AttentionState> = ['needs_you', 'working', 'waiting'];

/** "now", "4m", "3h" or "2d" since `at`. */
export function sinceLabel(at: string, now = Date.now()): string {
  const minutes = Math.max(0, Math.round((now - Date.parse(at)) / 60_000));
  if (Number.isNaN(minutes) || minutes < 1) return 'now';
  if (minutes < 60) return `${minutes}m`;
  if (minutes < 60 * 24) return `${Math.round(minutes / 60)}h`;
  return `${Math.round(minutes / (60 * 24))}d`;
}

/**
 * Who is working, for every project, in one place: what needs the owner first, then what is moving,
 * what is queued and what has just finished. Terminals and board cards share one vocabulary.
 */
export function SwarmPanel({ rows, projects, onOpenAgents, onOpenBoard, onOpenRun, children }: SwarmPanelProps): ReactElement {
  const open = (row: AgentRow): void => {
    if (onOpenRun && row.key.startsWith('run:')) return onOpenRun(row.key.slice(4));
    if (!row.sessionId) return onOpenBoard();
    askToOpenSession(row.sessionId);
    onOpenAgents();
  };
  const count = (state: AttentionState): number => rows.filter((row) => row.state === state).length;

  return (
    <div className="kp-sp">
      <header className="kp-sp-head">
        <h2 className="kp-sp-title">At work now</h2>
        <ul className="kp-sp-counts" aria-label="Agents by state">
          {HEADLINE.map((state) => (
            <li key={state} className={count(state) > 0 ? `is-${state}` : 'is-zero'}>
              <AttentionGlyph state={state} />
              <b className="cc-num">{count(state)}</b>
              <span>{attentionLabel(state)}</span>
            </li>
          ))}
        </ul>
      </header>

      {rows.length === 0 ? (
        <div className="kp-sp-empty">
          <p>Nobody is working.</p>
          <p>Ask the Orchestrator for a change and press Launch workers: they show up here.</p>
          <button type="button" className="kp-ag-see-all" onClick={onOpenBoard}>
            Open the board
          </button>
        </div>
      ) : (
        ATTENTION_STATES.map(({ state, label }) => {
          const group = rows.filter((row) => row.state === state);
          if (group.length === 0) return null;
          return (
            <section key={state} className="kp-sp-group" aria-label={label}>
              <div className="kp-ag-section-head">
                <span className="kp-ag-section-label">
                  <AttentionGlyph state={state} /> {label} {group.length}
                </span>
              </div>
              {group.map((row) => (
                <button key={row.key} type="button" className="kp-sp-row" onClick={() => open(row)} title={row.detail}>
                  <AgentFace id={row.faceId} name={row.name} size={30} status={state === 'working' ? 'running' : undefined} />
                  <span className="kp-sp-row-text">
                    <strong>{row.name}</strong>
                    <small>
                      <b style={{ color: projectColor(projects, row.projectId) }}>
                        {projects.find((project) => project.id === row.projectId)?.name}
                      </b>{' '}
                      · {row.detail}
                    </small>
                  </span>
                  <time className="kp-sp-since cc-num" dateTime={row.at}>
                    {sinceLabel(row.at)}
                  </time>
                </button>
              ))}
            </section>
          );
        })
      )}

      {children}
    </div>
  );
}
