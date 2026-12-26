import { useEffect, useMemo, useRef, useState, type ReactElement, type ReactNode } from 'react';
import { ArrowRight, Check, ChevronDown, ChevronRight, Search, Square } from 'lucide-react';
import type { AgentRun, Project } from '../../../../../shared/commandCenter';
import type { RunStreamEvent } from '../../../../../shared/runActivity';
import { agentFaceType } from '../../agentFace';
import type { AgentRow } from '../../agentStatus';
import { api } from '../../apiClient';
import { MarkdownView } from '../../MarkdownView';
import { projectColor } from '../../projectColor';
import { acceptedOrders, CHECKS, COORDINATOR, facesOf, orderLabel, runIsLive, splitGoal, swarmScene, YOU, type SwarmMember, type SwarmOrder, type SwarmPost, type SwarmScene, type SwarmTask } from '../../swarmScene';
import { useRunEvents } from '../../useRunEvents';
import { sinceLabel, SwarmPanel } from '../SwarmPanel';
import { FacesContext, SwarmFace } from './SwarmFace';
import { SwarmGraph } from './SwarmGraph';
import './swarm.css';

type Tab = 'overview' | 'board' | 'members' | 'graph' | 'raw';

export interface SwarmHomeProps {
  rows: AgentRow[];
  runs: AgentRun[];
  projects: Project[];
  onOpenAgents: () => void;
  onOpenBoard: () => void;
  children?: ReactNode;
}

const ENDINGS: Record<string, string> = { succeeded: 'Done', done: 'Done', failed: 'Not accepted', stopped: 'Stopped' };
export const runLabel = (status: string): string => (runIsLive(status) ? 'Live' : ENDINGS[status] ?? status);

/** What the panel opens on: the work that is moving, else the last one. */
export function firstRun(runs: AgentRun[]): AgentRun | undefined {
  const byAge = [...runs].sort((a, b) => b.startedAt.localeCompare(a.startedAt));
  return byAge.find((run) => runIsLive(run.status)) ?? byAge[0];
}

/** The tasks of a run, read again when the run says something new about them. */
function useRunTasks(run: AgentRun | undefined, turns: number): SwarmTask[] {
  const [found, setFound] = useState<{ run: string; tasks: SwarmTask[] }>({ run: '', tasks: [] });
  const id = run?.id;
  const projectId = run?.projectId;
  const status = run?.status;
  useEffect(() => {
    if (!id || !projectId) return;
    let live = true;
    api.projectTree(projectId).then(
      (tree) => {
        const node = tree.runs.find((item) => item.run.id === id);
        if (live) setFound({ run: id, tasks: node?.agents.flatMap((agent) => agent.tasks) ?? [] });
      },
      () => undefined,
    );
    return () => { live = false; };
  }, [id, projectId, status, turns]);
  return found.run === id ? found.tasks : [];
}

/**
 * The right panel's home: the swarm of one run, in five tabs, and one press away everybody who is
 * working on every project.
 */
export function SwarmHome({ rows, runs, projects, onOpenAgents, onOpenBoard, children }: SwarmHomeProps): ReactElement {
  const [chosen, setChosen] = useState<string | null>(null);
  const [listing, setListing] = useState(false);
  const run = runs.find((item) => item.id === chosen) ?? firstRun(runs);
  const waiting = rows.filter((row) => row.state === 'needs_you').length;

  if (!run || listing) {
    return (
      <div className="kp-sw-list">
        {runs.length > 0 && <SwarmList runs={runs} projects={projects} current={run?.id} onPick={(id) => { setChosen(id); setListing(false); }} />}
        <SwarmPanel rows={rows} projects={projects} onOpenAgents={onOpenAgents} onOpenBoard={onOpenBoard} onOpenRun={(id) => { setChosen(id); setListing(false); }}>{children}</SwarmPanel>
      </div>
    );
  }
  return <Swarm key={run.id} run={run} projects={projects} waiting={waiting} onList={() => setListing(true)} />;
}

function SwarmList({ runs, projects, current, onPick }: { runs: AgentRun[]; projects: Project[]; current?: string; onPick: (id: string) => void }): ReactElement {
  const [all, setAll] = useState(false);
  const sorted = useMemo(() => [...runs].sort((a, b) => Number(runIsLive(b.status)) - Number(runIsLive(a.status)) || b.startedAt.localeCompare(a.startedAt)), [runs]);
  return (
    <section className="kp-sw-runs" aria-label="Swarms">
      <h2>Swarms</h2>
      {sorted.slice(0, all ? undefined : 6).map((run) => (
        <button key={run.id} type="button" aria-current={run.id === current || undefined} onClick={() => onPick(run.id)}>
          <i className={`kp-sw-dot is-${runIsLive(run.status) ? 'live' : run.status}`} />
          <span>
            <strong>{splitGoal(run.summary).title}</strong>
            <small><b style={{ color: projectColor(projects, run.projectId) }}>{projects.find((project) => project.id === run.projectId)?.name}</b> · {runLabel(run.status)}</small>
          </span>
          <time dateTime={run.startedAt}>{sinceLabel(run.startedAt)}</time>
        </button>
      ))}
      {sorted.length > 6 && <button type="button" className="kp-sw-more" onClick={() => setAll(!all)}>{all ? 'Show fewer' : `Show all ${sorted.length}`}</button>}
    </section>
  );
}

/** One swarm, in five tabs. Without `onList` it stands alone, inside a page that already says which one it is. */
export function Swarm({ run, projects, waiting = 0, onList }: { run: AgentRun; projects: Project[]; waiting?: number; onList?: () => void }): ReactElement {
  const events = useRunEvents(run.id, runIsLive(run.status));
  // A task changes when the engine says something about it, not at every line.
  const turns = useMemo(() => events.filter((event) => event.kind !== 'swarm_event' || JSON.stringify(event.payload).includes('wave_started')).length, [events]);
  const tasks = useRunTasks(run, turns);
  const goal = useMemo(() => ({ id: run.id, goal: run.summary, status: run.status, startedAt: run.startedAt }), [run.id, run.summary, run.status, run.startedAt]);
  const scene = useMemo(() => swarmScene(goal, tasks, events), [goal, tasks, events]);
  const [tab, setTab] = useState<Tab>('overview');
  const [who, setWho] = useState('');
  const everyone = scene.members.map((member) => member.name).join('\n');
  const faces = useMemo(() => facesOf(everyone.split('\n'), agentFaceType), [everyone]);
  const read = (name: string): void => { setWho(name); setTab('board'); };
  const tabs: { id: Tab; label: string; count?: number }[] = [
    { id: 'overview', label: 'Overview' },
    { id: 'board', label: 'Board', count: scene.posts.length },
    { id: 'members', label: 'Members', count: scene.members.length },
    { id: 'graph', label: 'Graph' },
    { id: 'raw', label: 'Raw' },
  ];

  return (
    <FacesContext.Provider value={faces}>
    <div className="kp-sw">
      {onList && <>
      <header className="kp-sw-head">
        <button type="button" className="kp-sw-title" onClick={onList} title="All swarms and everybody at work">
          <strong>{scene.title}</strong>
          <ChevronDown size={15} aria-hidden="true" />
        </button>
        <span className={`kp-sw-live is-${scene.live ? 'working' : scene.status}`}><i className={`kp-sw-dot is-${scene.live ? 'live' : scene.status}`} />{scene.live ? 'Live' : runLabel(scene.status)}</span>
      </header>
      <p className="kp-sw-where">
        <b style={{ color: projectColor(projects, run.projectId) }}>{projects.find((project) => project.id === run.projectId)?.name}</b>
        <time dateTime={run.startedAt}>{new Date(run.startedAt).toLocaleString([], { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' })}</time>
        {waiting > 0 && <button type="button" onClick={onList}>{waiting} {waiting === 1 ? 'needs' : 'need'} you</button>}
      </p>
      </>}
      <div className="kp-sw-tabs" role="tablist" aria-label="Swarm">
        {tabs.map((item) => (
          <button
            key={item.id} type="button" role="tab" id={`kp-sw-tab-${item.id}`} aria-selected={tab === item.id} aria-controls="kp-sw-body" tabIndex={tab === item.id ? 0 : -1}
            onClick={() => { setTab(item.id); if (item.id === 'board') setWho(''); }}
            onKeyDown={(event) => {
              const step = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0;
              if (!step) return;
              const next = tabs[(tabs.indexOf(item) + step + tabs.length) % tabs.length];
              setTab(next.id);
              document.getElementById(`kp-sw-tab-${next.id}`)?.focus();
            }}
          >
            {item.label}{item.count !== undefined && <span className="cc-num">{item.count}</span>}
          </button>
        ))}
      </div>
      <div className={`kp-sw-body is-${tab}`} id="kp-sw-body" role="tabpanel" aria-labelledby={`kp-sw-tab-${tab}`}>
        {tab === 'overview' && <Overview scene={scene} runId={run.id} onRead={read} onMembers={() => setTab('members')} />}
        {tab === 'board' && <Board scene={scene} who={who} onWho={setWho} />}
        {tab === 'members' && <Members scene={scene} onRead={read} />}
        {tab === 'graph' && <SwarmGraph run={goal} live={scene.live} tasks={tasks} events={events} onRead={read} />}
        {tab === 'raw' && <Raw events={events} />}
      </div>
    </div>
    </FacesContext.Provider>
  );
}

function StopButton({ runId }: { runId: string }): ReactElement {
  const [step, setStep] = useState<'idle' | 'ask' | 'busy'>('idle');
  const [error, setError] = useState('');
  const stop = (): void => {
    setStep('busy');
    api.stopRun(runId).catch((cause: unknown) => { setError(cause instanceof Error ? cause.message : 'Could not stop it'); setStep('idle'); });
  };
  if (step === 'ask') {
    return (
      <div className="kp-sw-stop" role="group" aria-label="Stop the workers">
        <span>Stop every worker of this swarm?</span>
        <button type="button" onClick={() => setStep('idle')}>Keep going</button>
        <button type="button" className="is-danger" onClick={stop}>Stop</button>
      </div>
    );
  }
  return (
    <div className="kp-sw-stop">
      <button type="button" disabled={step === 'busy'} onClick={() => setStep('ask')}><Square size={11} aria-hidden="true" />{step === 'busy' ? 'Stopping…' : 'Stop the workers'}</button>
      {error && <span role="alert">{error}</span>}
    </div>
  );
}

const plain = (said: string): string => said.replace(/`/g, '');

function Overview({ scene, runId, onRead, onMembers }: { scene: SwarmScene; runId: string; onRead: (name: string) => void; onMembers: () => void }): ReactElement {
  const [tasksOpen, setTasksOpen] = useState(false);
  const accepted = acceptedOrders(scene);
  const total = scene.orders.length;
  const roles: SwarmMember['role'][] = ['Coordinator', 'Worker', 'Reviewer'];
  return (
    <>
      <section className="kp-sw-card kp-sw-goal">
        <h3>Goal</h3>
        <strong>{scene.title}</strong>
        {scene.line && <p>{scene.line}</p>}
      </section>
      {scene.outcome && (
        <section className={`kp-sw-outcome is-${scene.outcome.tone}`}>
          <strong>{scene.outcome.title}</strong>
          {scene.outcome.detail && <p>{scene.outcome.detail}</p>}
        </section>
      )}
      {total > 0 && (
        <section className="kp-sw-card kp-sw-tasks">
          <button type="button" aria-expanded={tasksOpen} onClick={() => setTasksOpen(!tasksOpen)}>
            <i className={accepted === total ? 'is-all' : ''}><Check size={11} aria-hidden="true" /></i>
            <span><b className="cc-num">{accepted} of {total}</b> {total === 1 ? 'order' : 'orders'} done</span>
            <ChevronDown size={16} aria-hidden="true" />
          </button>
          {tasksOpen && (
            <ul>{scene.orders.map((order) => <li key={order.name}><i className={`kp-sw-dot is-${order.state}`} /><span>{plain(order.title)}</span><small>{orderLabel(order.state)}</small></li>)}</ul>
          )}
        </section>
      )}
      {scene.live && <StopButton runId={runId} />}
      <h3 className="kp-sw-h">Orders</h3>
      {total === 0 && <p className="kp-sw-none">{scene.live ? 'The Orchestrator is writing the orders.' : 'No order was sent.'}</p>}
      {scene.orders.map((order) => <OrderCard key={order.name} order={order} onRead={onRead} />)}
      <h3 className="kp-sw-h">The team</h3>
      <button type="button" className="kp-sw-card kp-sw-team" onClick={onMembers} aria-label="See the members">
        {roles.map((role) => {
          const group = scene.members.filter((member) => member.role === role);
          if (group.length === 0) return null;
          return (
            <span key={role}>
              <span className="kp-sw-faces">{group.slice(0, 3).map((member) => <SwarmFace key={member.name} name={member.name} tile size={role === 'Coordinator' ? 56 : 40} status={member.state === 'working' ? 'running' : undefined} />)}</span>
              <span><strong>{role === 'Coordinator' ? 'Orchestrator' : group.length === 1 ? role : `${role}s`}</strong><small className="cc-num">{group.length}</small></span>
            </span>
          );
        })}
      </button>
    </>
  );
}

function OrderCard({ order, onRead }: { order: SwarmOrder; onRead: (name: string) => void }): ReactElement {
  const [open, setOpen] = useState(false);
  const passed = order.steps.filter((step) => step.state === 'ok' || step.state === 'warn').length;
  return (
    <section className={`kp-sw-card kp-sw-order is-${order.state}`}>
      <button type="button" aria-expanded={open} onClick={() => setOpen(!open)}>
        <i className={`kp-sw-dot is-${order.state}`} />
        <strong>{order.name}</strong>
        <small>{orderLabel(order.state)}</small>
        <span className="kp-sw-bar" role="img" aria-label={`${passed} of ${order.steps.length} steps passed`}>{order.steps.map((step) => <i key={step.label} className={`is-${step.state}`} />)}</span>
        <span className="cc-num">{passed}/{order.steps.length}</span>
        <ChevronRight size={15} aria-hidden="true" />
        <span className="kp-sw-order-title">{plain(order.title)}</span>
      </button>
      {open && (
        <div className="kp-sw-order-more">
          <ul className="kp-sw-steps">{order.steps.map((step) => <li key={step.label} className={`is-${step.state}`}>{step.label}</li>)}</ul>
          {order.why && <p>{plain(order.why)}</p>}
          <dl>
            {order.files.length > 0 && <><dt>Files</dt><dd>{order.files.map((file) => <code key={file}>{file}</code>)}</dd></>}
            {order.model && <><dt>Model</dt><dd>{order.model}</dd></>}
            {order.attempts > 1 && <><dt>Attempts</dt><dd>{order.attempts}</dd></>}
            {order.dependsOn.length > 0 && <><dt>After</dt><dd>{order.dependsOn.join(', ')}</dd></>}
          </dl>
          <button type="button" className="kp-sw-link" onClick={() => onRead(order.name)}>Read what they said</button>
        </div>
      )}
    </section>
  );
}

const atName = (name: string): string => (name === YOU ? 'you' : `@${name}`);

function Post({ post }: { post: SwarmPost }): ReactElement {
  const [open, setOpen] = useState(false);
  const long = post.text.length > 260 || post.text.split('\n').length > 7;
  const when = new Date(post.at);
  return (
    <li className={`kp-sw-post is-${post.tone}`}>
      <SwarmFace name={post.from} size={32} tile />
      <div>
        <header>
          <strong>{atName(post.from)}</strong>
          <span><ArrowRight size={11} aria-label="to" /> {atName(post.to)}</span>
          <time dateTime={post.at} title={when.toLocaleString()}>#{post.seq} · {when.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}</time>
        </header>
        <div className={long && !open ? 'kp-sw-text is-cut' : 'kp-sw-text'}><MarkdownView markdown={post.text} /></div>
        {long && <button type="button" className="kp-sw-link" aria-expanded={open} onClick={() => setOpen(!open)}>{open ? 'Show less' : 'Show all'}</button>}
      </div>
    </li>
  );
}

const PROBLEMS = '!';

function Board({ scene, who, onWho }: { scene: SwarmScene; who: string; onWho: (name: string) => void }): ReactElement {
  const [query, setQuery] = useState('');
  const end = useRef<HTMLDivElement>(null);
  const needle = query.trim().toLowerCase();
  const shown = scene.posts.filter((post) =>
    (!who || (who === PROBLEMS ? post.tone === 'fail' || post.tone === 'warn' : post.from === who || post.to === who || post.order === who))
    && (!needle || `${post.from} ${post.to} ${post.text}`.toLowerCase().includes(needle)));
  // The newest post is the one to read, as in a chat; whoever scrolled up to read stays there.
  const pinned = useRef(true);
  useEffect(() => {
    const box = end.current?.closest('.kp-sw-body');
    if (!box) return;
    const onScroll = (): void => { pinned.current = box.scrollHeight - box.scrollTop - box.clientHeight < 60; };
    box.addEventListener('scroll', onScroll, { passive: true });
    return () => box.removeEventListener('scroll', onScroll);
  }, []);
  useEffect(() => {
    const box = end.current?.closest('.kp-sw-body');
    if (box && pinned.current) box.scrollTop = who ? 0 : box.scrollHeight;
  }, [scene.posts.length, who]);

  return (
    <>
      <div className="kp-sw-search">
        <label><Search size={14} aria-hidden="true" /><input type="search" value={query} onChange={(event) => setQuery(event.target.value)} placeholder="Search" aria-label="Search the board" /></label>
        <select value={who} onChange={(event) => onWho(event.target.value)} aria-label="Whose posts">
          <option value="">Everyone</option>
          <option value={PROBLEMS}>Problems</option>
          {scene.members.map((member) => <option key={member.name} value={member.name}>@{member.name}</option>)}
        </select>
      </div>
      {shown.length === 0 ? <p className="kp-sw-none">{scene.posts.length === 0 ? 'Nobody has said anything yet.' : 'No post matches.'}</p> : <ol className="kp-sw-posts">{shown.map((post) => <Post key={post.seq} post={post} />)}</ol>}
      <div ref={end} />
    </>
  );
}

const DUTY: Record<SwarmMember['role'], string> = {
  Coordinator: 'Writes the orders and decides what is saved', Worker: 'Carries out one order', Checks: 'Runs the command that proves the work', Reviewer: 'Reads the work with another model',
};

function Members({ scene, onRead }: { scene: SwarmScene; onRead: (name: string) => void }): ReactElement {
  const [query, setQuery] = useState('');
  const needle = query.trim().toLowerCase();
  const shown = scene.members.filter((member) => !needle || `${member.name} ${member.role} ${member.model}`.toLowerCase().includes(needle));
  return (
    <>
      {scene.members.length > 6 && <div className="kp-sw-search"><label><Search size={14} aria-hidden="true" /><input type="search" value={query} onChange={(event) => setQuery(event.target.value)} placeholder="Search" aria-label="Search the members" /></label></div>}
      <ul className="kp-sw-members">
        {shown.map((member) => {
          const order = scene.orders.find((item) => item.name === member.name);
          return (
            <li key={`${member.role}:${member.name}`}>
              <button type="button" onClick={() => onRead(member.name)} title={`Read the posts of ${member.name}`}>
                <SwarmFace name={member.name} size={40} tile status={member.state === 'working' ? 'running' : undefined} />
                <span>
                  <strong>@{member.name}</strong>
                  <small>{order ? plain(order.title) : DUTY[member.role]}</small>
                  {member.model && member.role === 'Worker' && <small className="kp-sw-model">{member.model}</small>}
                </span>
                <span className={`kp-sw-state is-${member.state}`}>{member.role === 'Worker' ? orderLabel(member.state) : member.name === COORDINATOR && scene.live ? 'Working' : member.name === CHECKS ? 'Checks' : member.role}<small className="cc-num">{member.posts} {member.posts === 1 ? 'post' : 'posts'}</small></span>
              </button>
            </li>
          );
        })}
      </ul>
      {shown.length === 0 && <p className="kp-sw-none">Nobody by that name.</p>}
    </>
  );
}

function Raw({ events }: { events: RunStreamEvent[] }): ReactElement {
  if (events.length === 0) return <p className="kp-sw-none">Nothing is recorded yet.</p>;
  return (
    <ol className="kp-sw-raw">
      {events.map((event, index) => {
        const payload = event.payload as { type?: string } | null;
        return (
          <li key={event.id ?? index}>
            <details>
              <summary><code>{payload?.type ?? event.kind}</code><span>{event.agent}</span><time dateTime={event.created_at}>{event.created_at ? new Date(event.created_at).toLocaleTimeString() : ''}</time></summary>
              <pre>{JSON.stringify(event.payload, null, 2)}</pre>
            </details>
          </li>
        );
      })}
    </ol>
  );
}
