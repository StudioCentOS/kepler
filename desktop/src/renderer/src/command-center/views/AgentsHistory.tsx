import { useEffect, useMemo, useState, type ReactElement } from 'react';
import { ArrowLeft, ChevronLeft, ChevronRight } from 'lucide-react';
import type { AgentHistory, AgentTerminal, HistoryAgent, HistoryMeasure, HistoryMessage } from '../../../../shared/terminals';
import { between, dayAfter, dayOf, duration, machineOf, MEASURES, partners, sameDay } from '../agentHistory';
import { api } from '../apiClient';
import './agentsNow.css';
import './agentsHistory.css';

/** What is on the screens now, or what was said before. */
export function AgentsTabs({ past, onPick }: { past: boolean; onPick: (past: boolean) => void }): ReactElement {
  return (
    <div className="kp-past-tabs" role="group" aria-label="What to show">
      <button type="button" aria-pressed={!past} onClick={() => onPick(false)}>Now</button>
      <button type="button" aria-pressed={past} onClick={() => onPick(true)}>History</button>
    </div>
  );
}

const time = (at: string): string => new Date(at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });

function Day({ day, onDay }: { day: Date; onDay: (day: Date) => void }): ReactElement {
  const today = sameDay(day, new Date());
  return (
    <div className="kp-past-day">
      <button type="button" className="ag-icon-btn" aria-label="The day before" onClick={() => onDay(dayAfter(day, -1))}><ChevronLeft size={16} aria-hidden="true" /></button>
      <input
        type="date"
        aria-label="Day"
        value={dayOf(day)}
        max={dayOf(new Date())}
        onChange={({ target }) => { if (target.value) onDay(new Date(`${target.value}T00:00`)); }}
      />
      <button type="button" className="ag-icon-btn" aria-label="The day after" disabled={today} onClick={() => onDay(dayAfter(day, 1))}><ChevronRight size={16} aria-hidden="true" /></button>
    </div>
  );
}

/** The numbers of one agent. Each opens the events it is made of. */
function Scorecard({ agent, nameOf }: { agent: HistoryAgent; nameOf: (id: string) => string }): ReactElement {
  const [open, setOpen] = useState<string | null>(null);
  const shown = MEASURES.find(({ key }) => key === open);
  const written = (measure: HistoryMeasure, time?: boolean): ReactElement => {
    if (measure.value === null) return <em>not measured</em>;
    return <strong>{time ? duration(measure.value) : measure.value.toLocaleString()}</strong>;
  };
  return (
    <section className="kp-past-score" aria-label="Scorecard">
      <ul>
        {MEASURES.map(({ key, label, time }) => (
          <li key={key}>
            <button type="button" aria-expanded={open === key} disabled={agent[key].events.length === 0} onClick={() => setOpen(open === key ? null : key)}>
              {written(agent[key], time)}
              <span>{label}</span>
            </button>
          </li>
        ))}
      </ul>
      {shown && (
        <ol aria-label={shown.label}>
          {agent[shown.key].events.map((event) => (
            <li key={event.id}>
              <time dateTime={event.at}>{time(event.at)}</time>
              {event.about && <b translate="no">{nameOf(event.about)}</b>}
              {event.text && <span translate="no">{event.text}</span>}
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}

function Message({ message, own, nameOf }: { message: HistoryMessage; own: boolean; nameOf: (id: string) => string }): ReactElement {
  return (
    <li className={own ? 'is-own' : undefined}>
      <header>
        {message.from && <b translate="no">{nameOf(message.from)}</b>}
        {!message.from && <b>{message.author === 'person' ? 'You' : 'Sender not known'}</b>}
        <span aria-hidden="true">→</span>
        {message.to ? <b translate="no">{nameOf(message.to)}</b> : <b>Receiver not known</b>}
        <time dateTime={message.at}>{time(message.at)}</time>
      </header>
      {message.text !== null && <p translate="no">{message.text}</p>}
      {message.text === null && message.letters !== null && <p className="is-closed"><span>{message.letters.toLocaleString()}</span> <span>letters, words not kept</span></p>}
      {message.text === null && message.letters === null && <p className="is-closed">Words not known</p>}
      <footer>
        {message.answeredAfter !== null && <><span>Answered after</span> <span>{duration(message.answeredAfter)}</span></>}
        {message.answeredAfter === null && message.from && <span>No answer</span>}
        {!message.arrived && <span>Not seen arriving</span>}
      </footer>
    </li>
  );
}

/** What the agents wrote to each other in a day, and how each one did. */
export function AgentsHistory({ terminals, onNow }: { terminals: AgentTerminal[]; onNow: () => void }): ReactElement {
  const [day, setDay] = useState(() => dayAfter(new Date(), 0));
  const [told, setTold] = useState<{ day: Date; history: AgentHistory } | null>(null);
  const [error, setError] = useState('');
  const [again, setAgain] = useState(0);
  const [project, setProject] = useState('');
  const [machine, setMachine] = useState('');
  const [chosen, setChosen] = useState<string | null>(null);
  const [other, setOther] = useState('');

  useEffect(() => {
    let left = false;
    setError('');
    api.agentHistory(day, dayAfter(day, 1)).then(
      (history) => { if (!left) setTold({ day, history }); },
      (failure) => { if (!left) setError(failure instanceof Error ? failure.message : 'The server did not answer'); },
    );
    return () => { left = true; };
  }, [day, again]);

  // The answer of another day is not shown under this one.
  const history = told && told.day === day ? told.history : null;
  const names = useMemo(() => {
    const here = history?.here ?? '';
    return new Map(terminals.map(({ id, name }) => [id.includes('/') ? id : `${here}/${id}`, name]));
  }, [terminals, history]);
  const nameOf = (id: string): string => names.get(id) || id;
  const agents = history?.agents ?? [];
  const projects = [...new Set(agents.flatMap((agent) => agent.projects))].sort();
  const machines = [...new Set(agents.map(({ id }) => machineOf(id)))].sort();
  const listed = agents
    .filter((agent) => (!project || agent.projects.includes(project)) && (!machine || machineOf(agent.id) === machine))
    .sort((a, b) => Number(b.lead) - Number(a.lead) || nameOf(a.id).localeCompare(nameOf(b.id)));
  const agent = listed.find(({ id }) => id === chosen);
  const all = history?.messages ?? [];
  const others = agent ? partners(all, agent.id) : [];
  const partner = others.includes(other) ? other : '';
  const messages = agent ? between(all, agent.id, partner) : [];
  const missing = (history?.machines ?? []).filter((one) => one.partial || !one.readAt);

  return (
    <div className={`kp-now kp-past${agent ? ' is-open' : ''}`}>
      <section className="kp-now-list" aria-label="Agents">
        <header>
          <h1>Agents</h1>
          <AgentsTabs past onPick={(past) => { if (!past) onNow(); }} />
          <Day day={day} onDay={setDay} />
        </header>
        {error && (
          <div className="kp-now-error" role="alert">
            <p>{error}</p>
            <button type="button" className="cc-btn" onClick={() => setAgain(again + 1)}>Try again</button>
          </div>
        )}
        {!history && !error && <p className="kp-past-wait" role="status">Reading the history…</p>}
        {history && !history.available && (
          <div className="kp-now-empty">
            <strong>No history is kept</strong>
            <p>Name a folder of yours in KEPLER_HISTORY, and what your agents write to each other is kept there.</p>
          </div>
        )}
        {missing.length > 0 && (
          <p className="kp-past-missing"><span>Not measured in full:</span> <span translate="no">{missing.map(({ name }) => name).join(', ')}</span></p>
        )}
        {agents.length > 0 && (
          <div className="kp-past-filters">
            <select className="cc-select" aria-label="Project" value={project} onChange={({ target }) => setProject(target.value)}>
              <option value="">Every project</option>
              {projects.map((name) => <option key={name} value={name} translate="no">{name}</option>)}
            </select>
            <select className="cc-select" aria-label="Machine" value={machine} onChange={({ target }) => setMachine(target.value)}>
              <option value="">Every machine</option>
              {machines.map((name) => <option key={name} value={name} translate="no">{name}</option>)}
            </select>
          </div>
        )}
        <ul>
          {listed.map(({ id, lead, projects: where }) => (
            <li key={id}>
              <button type="button" aria-current={id === agent?.id || undefined} onClick={() => { setChosen(id); setOther(''); }}>
                <span className="cc-num">{between(all, id, '').length}</span>
                <strong translate="no">{nameOf(id)}</strong>
                <small>{lead && <span>Orchestrator</span>}{lead && ' · '}<span translate="no">{[machineOf(id), ...where].join(' · ')}</span></small>
              </button>
            </li>
          ))}
        </ul>
        {history?.available && listed.length === 0 && (
          <div className="kp-now-empty">
            <strong>Nobody wrote that day</strong>
            <p>Choose another day, or every project and machine.</p>
          </div>
        )}
      </section>
      <section className="kp-now-screen" aria-label="Conversation">
        {agent ? (
          <>
            <header>
              <button type="button" className="ag-icon-btn kp-now-back" onClick={() => setChosen(null)} aria-label="Back to the agents">
                <ArrowLeft size={16} aria-hidden="true" />
              </button>
              <div>
                <h2 translate="no">{nameOf(agent.id)}</h2>
                <small translate="no">{agent.id}</small>
              </div>
              <select className="cc-select" aria-label="With" value={partner} onChange={({ target }) => setOther(target.value)}>
                <option value="">With everyone</option>
                {others.map((id) => (id === 'you' ? <option key={id} value={id}>With you</option> : <option key={id} value={id} translate="no">{nameOf(id)}</option>))}
              </select>
            </header>
            <div className="kp-past-talk" tabIndex={0} role="region" aria-label="Messages">
              <Scorecard key={agent.id} agent={agent} nameOf={nameOf} />
              {history?.cut && <p className="kp-past-missing">The day has more messages than fit here: these are the last ones.</p>}
              {messages.length === 0 && <p className="kp-past-wait">No messages with these choices.</p>}
              <ol>
                {messages.map((message) => <Message key={message.id} message={message} own={message.from === agent.id} nameOf={nameOf} />)}
              </ol>
            </div>
          </>
        ) : (
          <div className="kp-now-empty">
            <strong>Pick an agent</strong>
            <p>Its messages of the day show here in order, with how it did.</p>
          </div>
        )}
      </section>
    </div>
  );
}
