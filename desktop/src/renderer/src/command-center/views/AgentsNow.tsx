import { useCallback, useEffect, useMemo, useRef, useState, type ReactElement } from 'react';
import { ArrowLeft, ArrowUp } from 'lucide-react';
import type { Project } from '../../../../shared/commandCenter';
import type { AgentTerminal, TerminalQuestion } from '../../../../shared/terminals';
import { ATTENTION_STATES, type AgentRow } from '../agentStatus';
import { nowItems, type NowItem } from '../agentsNow';
import { api } from '../apiClient';
import { AttentionBadge, AttentionGlyph } from '../components/AttentionBadge';
import { AgentsHistory, AgentsTabs } from './AgentsHistory';
import './agentsNow.css';

const LIST_EVERY = 4000;
const SCREEN_EVERY = 2500;

/** Reads at once and then every so often, only while the page is in view. A slow answer is not asked twice. */
function useReading(read: () => Promise<void>, every: number): void {
  useEffect(() => {
    let busy = false;
    const tick = (): void => {
      if (busy || document.hidden) return;
      busy = true;
      void read().finally(() => {
        busy = false;
      });
    };
    tick();
    const timer = window.setInterval(tick, every);
    document.addEventListener('visibilitychange', tick);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', tick);
    };
  }, [read, every]);
}

const reason = (error: unknown): string => (error instanceof Error ? error.message : 'The server did not answer');

function TerminalScreen({ terminal, writable }: { terminal: AgentTerminal; writable: boolean }): ReactElement {
  const [question, setQuestion] = useState<TerminalQuestion | null>(null);
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState('');
  const box = useRef<HTMLPreElement>(null);
  const atEnd = useRef(true);
  const id = terminal.id;
  const read = useCallback(async () => {
    try {
      const screen = await api.terminalScreen(id);
      setText(screen.text.trimEnd());
      setQuestion(screen.question ?? null);
      setError('');
    } catch (failure) {
      setError(reason(failure));
    }
  }, [id]);
  useReading(read, SCREEN_EVERY);
  // It follows the end, until the person scrolls up to read.
  useEffect(() => {
    if (box.current && atEnd.current) box.current.scrollTop = box.current.scrollHeight;
  }, [text]);
  return (
    <>
      {error && <p className="kp-now-error" role="alert">{error}</p>}
      <pre
        ref={box}
        tabIndex={0}
        aria-label={`Screen of ${terminal.name || id}`}
        onScroll={({ currentTarget: at }) => {
          atEnd.current = at.scrollHeight - at.scrollTop - at.clientHeight < 40;
        }}
      >
        {text ?? (error ? '' : 'Reading the screen…')}
      </pre>
      {writable && question && <AnswerTerminal key={question.mark} id={id} question={question} onAnswered={() => { setQuestion(null); void read(); }} />}
    </>
  );
}

/** The lines of its question. The server compares the question with the one shown here before it chooses. */
function AnswerTerminal({ id, question, onAnswered }: { id: string; question: TerminalQuestion; onAnswered: () => void }): ReactElement {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const answer = (option: number): void => {
    if (busy) return;
    setBusy(true);
    setError('');
    api.answerTerminal(id, question.mark, option)
      .then(onAnswered, (failure) => { setError(reason(failure)); setBusy(false); });
  };
  return (
    <div className="kp-now-answer" role="group" aria-label="Your answer">
      {error && <p className="kp-now-error" role="alert">{error}</p>}
      {question.options.map((option, index) => (
        <button key={index} type="button" className="cc-btn" disabled={busy} onClick={() => answer(index)}>{option}</button>
      ))}
    </div>
  );
}

/** A line to the agent. What it asks is answered with a line of its question, never with words from here. */
function WriteToTerminal({ terminal }: { terminal: AgentTerminal }): ReactElement {
  const [text, setText] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const asks = terminal.status === 'blocked';
  const name = terminal.name || terminal.id;
  const send = (): void => {
    if (!text.trim() || busy || asks) return;
    setBusy(true);
    setError('');
    api.writeTerminal(terminal.id, text)
      .then(() => setText(''), (failure) => setError(reason(failure)))
      .finally(() => setBusy(false));
  };
  return (
    <form className="kp-now-write" onSubmit={(event) => { event.preventDefault(); send(); }}>
      {error && <p className="kp-now-error" role="alert">{error}</p>}
      <textarea
        rows={2}
        value={text}
        disabled={asks}
        aria-label={`Write to ${name}`}
        placeholder={asks ? 'It is asking something. Choose an answer above, or open its terminal.' : `Write to ${name}`}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key !== 'Enter' || event.shiftKey || event.nativeEvent.isComposing) return;
          event.preventDefault();
          send();
        }}
      />
      <button type="submit" className="ag-icon-btn" aria-label="Send" disabled={asks || busy || !text.trim()}>
        <ArrowUp size={16} aria-hidden="true" />
      </button>
    </form>
  );
}

/** Work for a new agent, in the project that is chosen. It starts where that project lives and goes on alone. */
function StartAgent({ projects, onStarted }: { projects: Project[]; onStarted: (id: string) => void }): ReactElement {
  const [projectId, setProjectId] = useState(projects[0]?.id ?? '');
  const [task, setTask] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const chosen = projects.find((project) => project.id === projectId) ?? projects[0];
  const start = (): void => {
    if (!chosen || !task.trim() || busy) return;
    setBusy(true);
    setError('');
    api.startTerminal(chosen.id, task)
      .then(({ id }) => { setTask(''); onStarted(id); }, (failure) => setError(reason(failure)))
      .finally(() => setBusy(false));
  };
  return (
    <form className="kp-now-start" onSubmit={(event) => { event.preventDefault(); start(); }}>
      {error && <p className="kp-now-error" role="alert">{error}</p>}
      <select className="cc-select" aria-label="Project" value={chosen?.id ?? ''} onChange={(event) => setProjectId(event.target.value)}>
        {projects.map((project) => (
          <option key={project.id} value={project.id}>{[project.name, project.homeMachine].filter(Boolean).join(' · ')}</option>
        ))}
      </select>
      <textarea rows={2} value={task} aria-label="What should the agent do?" placeholder="What should the agent do?" onChange={(event) => setTask(event.target.value)} />
      <button type="submit" className="cc-btn cc-btn-primary" disabled={busy || !task.trim()}>{busy ? 'Starting…' : 'Start an agent'}</button>
    </form>
  );
}

interface AgentsNowProps {
  rows: AgentRow[];
  projects: Project[];
  onOpenRow: (row: AgentRow) => void;
}

/** Who is working, who waits for you and what is finished, in one place: Kepler's agents and the ones in terminals. */
export function AgentsNow({ rows, projects, onOpenRow }: AgentsNowProps): ReactElement {
  const [terminals, setTerminals] = useState<AgentTerminal[]>([]);
  const [writable, setWritable] = useState(false);
  const [read, setRead] = useState(false);
  const [error, setError] = useState('');
  const [openKey, setOpenKey] = useState<string | null>(null);
  const [past, setPast] = useState(false);
  const load = useCallback(async () => {
    try {
      const told = await api.terminals();
      setTerminals(told.terminals);
      setWritable(told.writable);
      setError('');
    } catch (failure) {
      setError(reason(failure));
    }
    setRead(true);
  }, []);
  useReading(load, LIST_EVERY);

  const items = useMemo(() => nowItems(rows, terminals, projects), [rows, terminals, projects]);
  const homes = useMemo(() => projects.filter((project) => project.homeFolder && project.status !== 'archived'), [projects]);
  const open = items.find((item) => item.key === openKey && item.terminal);
  const pick = (item: NowItem): void => {
    if (item.terminal) setOpenKey(item.key);
    else if (item.row) onOpenRow(item.row);
  };

  if (past) return <AgentsHistory terminals={terminals} onNow={() => setPast(false)} />;
  return (
    <div className={`kp-now${open ? ' is-open' : ''}`}>
      <section className="kp-now-list" aria-label="Agents">
        <header>
          <h1>Agents</h1>
          <AgentsTabs past={false} onPick={setPast} />
          <p>
            {ATTENTION_STATES.filter(({ state }) => state === 'needs_you' || state === 'working').map(({ state, label }) => (
              <span key={state}>
                <AttentionGlyph state={state} />
                {items.filter((item) => item.state === state).length} {label.toLowerCase()}
              </span>
            ))}
          </p>
        </header>
        {error && <p className="kp-now-error" role="alert">{error}</p>}
        {writable && homes.length > 0 && <StartAgent projects={homes} onStarted={(id) => { setOpenKey(`terminal:${id}`); void load(); }} />}
        {ATTENTION_STATES.map(({ state, label }) => {
          const group = items.filter((item) => item.state === state);
          return group.length > 0 && (
            <section key={state} aria-label={label}>
              <h2>{label}<span className="cc-num">{group.length}</span></h2>
              <ul>
                {group.map((item) => (
                  <li key={item.key}>
                    <button type="button" aria-current={item.key === open?.key || undefined} onClick={() => pick(item)}>
                      <AttentionGlyph state={state} label={label} />
                      <strong>{item.title}</strong>
                      <small>{item.where}</small>
                    </button>
                  </li>
                ))}
              </ul>
            </section>
          );
        })}
        {read && !error && items.length === 0 && (
          <div className="kp-now-empty">
            <strong>Nobody is at work</strong>
            <p>An agent shows here as soon as you ask for something in a chat.</p>
          </div>
        )}
      </section>
      <section className="kp-now-screen" aria-label="Terminal">
        {open?.terminal ? (
          <>
            <header>
              <button type="button" className="ag-icon-btn kp-now-back" onClick={() => setOpenKey(null)} aria-label="Back to the agents">
                <ArrowLeft size={16} aria-hidden="true" />
              </button>
              <div>
                <h2>{open.title}</h2>
                <small>{open.where}</small>
              </div>
              <AttentionBadge state={open.state} />
            </header>
            <TerminalScreen key={open.key} terminal={open.terminal} writable={writable} />
            {writable && <WriteToTerminal key={`write-${open.key}`} terminal={open.terminal} />}
          </>
        ) : (
          <div className="kp-now-empty">
            <strong>Pick an agent</strong>
            <p>One in a terminal shows its screen here, as it moves. One of Kepler opens where its work is.</p>
          </div>
        )}
      </section>
    </div>
  );
}
