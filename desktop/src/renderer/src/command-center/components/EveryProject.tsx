import { ArrowRight, Check, ExternalLink, Plus } from 'lucide-react';
import { useMemo, useState, type ReactElement } from 'react';
import { ThinkingOrb } from 'thinking-orbs';
import type { Agent, Project, Task } from '../../../../shared/commandCenter';
import { EVERY_COLUMNS, everyBoard, isLive, stuckWord, type EveryColumn, type ProjectCards } from '../everyProject';
import type { NeedsYouEntry } from '../needsYou';
import { AgentFace } from './AgentFace';
import './everyProject.css';

interface EveryProjectProps {
  tasks: Task[];
  projects: Project[];
  agents: Agent[];
  asks: NeedsYouEntry[];
  query: string;
  now: number;
  /** The project in focus: a new card starts there. */
  projectId: string;
  onOpenTask: (taskId: string) => void;
  onOpenAsks?: () => void;
  onOpenProject: (projectId: string) => void;
  onAdd: (projectId: string, title: string) => void;
  /** The owner's yes: the card goes back to the agents. */
  onGoOn: (taskId: string) => void;
}

/** How many cards of one project a column shows before it sends to the project itself. */
const SHOWN: Record<EveryColumn, number> = { yours: 3, doing: 3, todo: 2, done: 3 };

/** One board over every project. The project's own board has the detail; this one answers "what now?". */
export function EveryProject({ tasks, projects, agents, asks, query, now, projectId, onOpenTask, onOpenAsks, onOpenProject, onAdd, onGoOn }: EveryProjectProps): ReactElement {
  const board = useMemo(() => everyBoard(tasks, projects, asks, now, query), [tasks, projects, asks, now, query]);
  const open = useMemo(() => projects.filter((project) => project.status !== 'archived').sort((a, b) => a.name.localeCompare(b.name)), [projects]);
  const [draft, setDraft] = useState('');
  const [into, setInto] = useState('');
  const chosen = open.some((project) => project.id === into) ? into : open.some((project) => project.id === projectId) ? projectId : (open[0]?.id ?? '');
  const nameOf = (id: string): string => projects.find((project) => project.id === id)?.name ?? '';

  const card = (task: Task, column: EveryColumn): ReactElement => {
    const agent = agents.find((item) => item.id === task.assigneeAgentId);
    const who = agent?.name ?? task.workerName;
    const word = column === 'doing' || column === 'todo' ? stuckWord(task) : undefined;
    const proof = column === 'done' ? task.evidence.at(-1) : undefined;
    return (
      <li key={task.id} className={`kp-ev-card is-${column}`}>
        <button type="button" className="kp-ev-open" onClick={() => onOpenTask(task.id)}>
          {column === 'yours' && <span className="kp-ev-project">{nameOf(task.projectId)}</span>}
          <span className="kp-ev-title">{task.title}</span>
          {column === 'yours' && task.blockedReason && <span className="kp-ev-why">{task.blockedReason}</span>}
          {word && <span className="kp-ev-word">{word}</span>}
          {proof && (
            <span className="kp-ev-proof">
              <Check size={13} aria-hidden="true" /> {proof}
            </span>
          )}
          {isLive(task) && (
            <span className="kp-ev-live">
              {agent && <AgentFace id={agent.id} name={agent.name} status="running" size={20} />}
              <span>{who ?? 'A worker'} is on it</span>
              <ThinkingOrb state="working" size={20} theme="auto" aria-hidden="true" />
            </span>
          )}
        </button>
        {column === 'yours' && (
          <button type="button" className="kp-hb-btn is-primary" onClick={() => onGoOn(task.id)}>
            Yes, go on
          </button>
        )}
        {task.sourceUrl && (
          <a className="kp-ev-source" href={task.sourceUrl} target="_blank" rel="noreferrer">
            Open in {task.sourceProvider === 'github' ? 'GitHub' : task.sourceProvider} <ExternalLink size={13} aria-hidden="true" />
          </a>
        )}
      </li>
    );
  };

  const group = ({ project, tasks: own }: ProjectCards, column: EveryColumn): ReactElement => (
    <section key={project.id} className="kp-ev-group" aria-label={project.name}>
      <button type="button" className="kp-ev-head" onClick={() => onOpenProject(project.id)} title={`Open the board of ${project.name}`}>
        <span>{project.name}</span>
        <ArrowRight size={13} aria-hidden="true" />
      </button>
      <ul>{own.slice(0, SHOWN[column]).map((task) => card(task, column))}</ul>
      {own.length > SHOWN[column] && (
        <button type="button" className="kp-ev-more" onClick={() => onOpenProject(project.id)}>
          {own.length - SHOWN[column]} more in {project.name}
        </button>
      )}
    </section>
  );

  const yours = (
    <>
      <ul>
        {board.asks.map((ask) => (
          <li key={ask.id} className="kp-ev-card is-yours">
            <button type="button" className="kp-ev-open" onClick={onOpenAsks}>
              <span className="kp-ev-title">{ask.title}</span>
              {ask.detail && <span className="kp-ev-why">{ask.detail}</span>}
              <span className="kp-ev-word">Press to answer</span>
            </button>
          </li>
        ))}
        {board.yours.map((task) => card(task, 'yours'))}
      </ul>
      {board.later > 0 && <p className="kp-ev-note">{board.later} more can wait for tomorrow.</p>}
    </>
  );

  return (
    <div className="kp-ev">
      {EVERY_COLUMNS.map((column) => (
        <section key={column.id} className="kp-ev-col" data-column={column.id} data-empty={board.counts[column.id] === 0} aria-label={column.label}>
          <h2>
            {column.label} <b>{board.counts[column.id]}</b>
          </h2>
          {column.id === 'todo' && (
            <form
              className="kp-ev-add"
              onSubmit={(event) => {
                event.preventDefault();
                const title = draft.trim();
                if (!title || !chosen) return;
                onAdd(chosen, title);
                setDraft('');
              }}
            >
              <input className="cc-input" aria-label="New card" placeholder="New card" value={draft} onChange={(event) => setDraft(event.target.value)} />
              <select className="cc-input" aria-label="Project of the new card" value={chosen} onChange={(event) => setInto(event.target.value)}>
                {open.map((project) => (
                  <option key={project.id} value={project.id}>{project.name}</option>
                ))}
              </select>
              <button type="submit" className="kp-hb-btn" aria-label="Add the card" disabled={!draft.trim()}>
                <Plus size={14} aria-hidden="true" />
              </button>
            </form>
          )}
          {board.counts[column.id] === 0 ? (
            <p className="kp-ev-note">{query.trim() ? 'Nothing matches.' : column.empty}</p>
          ) : column.id === 'yours' ? (
            yours
          ) : (
            board[column.id].map((item) => group(item, column.id))
          )}
        </section>
      ))}
    </div>
  );
}
