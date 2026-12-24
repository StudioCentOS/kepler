// Every plan the Orchestrator wrote, in one place: start it, change it, follow its swarm, delete it.
import { useCallback, useEffect, useMemo, useRef, useState, type ReactElement } from 'react';
import { ArrowLeft, GraduationCap, MessageSquare, Pencil, Repeat, RotateCcw, Search, Trash2 } from 'lucide-react';
import type { ChatPlan } from '../../../../shared/chatPlans';
import type { AgentRun, EngineeringVertical, Project } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { agentFaceType } from '../agentFace';
import { PlanLaunch, taskBranch, taskOutcome, taskUnproven } from '../components/AntigravityThreadView';
import { MarkdownView } from '../MarkdownView';
import { PlanDecisionCard } from '../components/PlanDecisionCard';
import { PlanEditor } from '../components/plans/PlanEditor';
import { sinceLabel } from '../components/SwarmPanel';
import { FacesContext, SwarmFace } from '../components/swarm/SwarmFace';
import { Swarm } from '../components/swarm/SwarmHome';
import { UndoBar } from '../components/UndoBar';
import { readOrder } from '../planOrders';
import { planDone, planGroups, planState, planTitle, PLAN_LABEL } from '../planState';
import { projectColor } from '../projectColor';
import { facesOf } from '../swarmScene';
import './plans.css';

interface Props {
  projects: Project[];
  runs: AgentRun[];
  verticals: EngineeringVertical[];
  onOpenConversation: (id: string) => void;
  /** Opens a new conversation, where a plan is asked for. */
  onAsk: () => void;
  /** Makes a workflow of a plan that worked, to run it again. */
  onRepeat: (projectId: string, text: string) => void;
  /** Makes a skill of a plan that worked. */
  onTeach: (text: string) => void;
  /** A run started: the rest of the app reads it. */
  onStarted: () => void;
  onToast: (message: string) => void;
}

const why = (cause: unknown, fallback: string): string => (cause instanceof Error ? cause.message : fallback);
/** At work, a plan is read again this often. */
const REFRESH_MS = 5000;

export function PlansView({ projects, runs, verticals, onOpenConversation, onAsk, onRepeat, onTeach, onStarted, onToast }: Props): ReactElement {
  const [plans, setPlans] = useState<ChatPlan[] | null>(null);
  const [failed, setFailed] = useState('');
  const [trash, setTrash] = useState(false);
  const [query, setQuery] = useState('');
  const [chosen, setChosen] = useState<string | null>(null);
  const [gone, setGone] = useState<ChatPlan | null>(null);
  const forget = useCallback(() => setGone(null), []);

  // Only the last request counts: a slow list of the others must not replace the deleted ones.
  const asked = useRef(0);
  const load = useCallback(async (): Promise<void> => {
    const mine = ++asked.current;
    try {
      const { plans: found } = await api.chatPlans(trash);
      if (mine !== asked.current) return;
      setPlans(found);
      setFailed('');
    } catch (cause) {
      if (mine === asked.current) setFailed(why(cause, 'The plans did not load.'));
    }
  }, [trash]);
  useEffect(() => {
    setPlans(null);
    void load();
  }, [load]);
  const busy = Boolean(plans?.some((plan) => planState(plan) === 'working'));
  useEffect(() => {
    const again = (): void => { if (!document.hidden) void load(); };
    const timer = busy ? setInterval(again, REFRESH_MS) : undefined;
    window.addEventListener('focus', again);
    return () => {
      clearInterval(timer);
      window.removeEventListener('focus', again);
    };
  }, [busy, load]);

  const needle = query.trim().toLowerCase();
  const shown = useMemo(
    () => (plans ?? []).filter((plan) => !needle || `${plan.request}\n${plan.orders.join('\n')}\n${projects.find((project) => project.id === plan.projectId)?.name ?? ''}`.toLowerCase().includes(needle)),
    [plans, needle, projects],
  );
  const groups = useMemo(() => (trash ? [{ title: 'Deleted', plans: shown }] : planGroups(shown)), [shown, trash]);
  const first = groups[0]?.plans[0];
  const plan = shown.find((item) => item.turnId === chosen) ?? first;

  const setDeleted = async (target: ChatPlan, deleted: boolean): Promise<void> => {
    setPlans((all) => all && all.filter((item) => item.turnId !== target.turnId || deleted === trash));
    setGone(null);
    try {
      await api.updateChatPlan(target.turnId, { deleted });
      if (deleted) setGone(target);
      else setChosen(target.turnId);
    } catch (cause) {
      onToast(why(cause, deleted ? 'The plan was not deleted.' : 'The plan was not put back.'));
    }
    await load();
  };

  if (failed && !plans) {
    return (
      <div className="kp-vault-state" role="alert">
        <p>{failed}</p>
        <button type="button" className="kp-vault-btn" onClick={() => void load()}>Try again</button>
      </div>
    );
  }
  if (!plans) return <div className="kp-vault-state" aria-busy="true">Loading the plans…</div>;

  return (
    <div className={`kp-plans${chosen ? ' has-open' : ''}`}>
      <aside className="kp-plans-list" aria-label="Plans">
        <label className="kp-vault-search">
          <Search size={13} aria-hidden="true" />
          <input type="search" aria-label="Search plans" placeholder="Search plans" value={query} onChange={(event) => setQuery(event.target.value)} />
        </label>
        {groups.map((group) => group.plans.length > 0 && (
          <section key={group.title} aria-label={group.title}>
            <h2>{group.title} <span className="cc-num">{group.plans.length}</span></h2>
            {group.plans.map((item) => <PlanRow key={item.turnId} plan={item} projects={projects} current={item.turnId === plan?.turnId} onOpen={() => setChosen(item.turnId)} />)}
          </section>
        ))}
        {shown.length === 0 && (needle || trash) && <p>{needle ? 'Nothing found.' : 'No deleted plans.'}</p>}
        <button type="button" className="kp-plans-trash" aria-pressed={trash} onClick={() => { setTrash(!trash); setChosen(null); }}>
          <Trash2 size={13} aria-hidden="true" /> {trash ? 'Back to the plans' : 'Deleted plans'}
        </button>
      </aside>

      {plan ? (
        <PlanPage
          key={plan.turnId}
          plan={plan}
          projects={projects}
          run={runs.find((run) => run.id === plan.runId)}
          verticals={verticals}
          onBack={() => setChosen(null)}
          onOpenConversation={onOpenConversation}
          onRepeat={onRepeat}
          onTeach={onTeach}
          onStarted={() => { void load(); onStarted(); }}
          onChanged={(next) => setPlans((all) => all && all.map((item) => (item.turnId === next.turnId ? next : item)))}
          onDelete={(deleted) => void setDeleted(plan, deleted)}
          onToast={onToast}
        />
      ) : (
        <div className="kp-plans-none">
          <h2>{trash ? 'Nothing deleted' : needle ? 'Nothing found' : 'No plans yet'}</h2>
          {!trash && !needle && (
            <>
              <p>Ask the Orchestrator for a piece of work. The plan it writes waits here until you start it.</p>
              <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={onAsk}>Ask for a plan</button>
            </>
          )}
        </div>
      )}
      {gone && <UndoBar name={planTitle(gone)} onUndo={() => void setDeleted(gone, false)} onGone={forget} />}
    </div>
  );
}

function PlanRow({ plan, projects, current, onOpen }: { plan: ChatPlan; projects: Project[]; current: boolean; onOpen: () => void }): ReactElement {
  const state = planState(plan);
  const project = projects.find((item) => item.id === plan.projectId);
  return (
    <button type="button" className="kp-plan-row" aria-current={current || undefined} onClick={onOpen}>
      <i className={`kp-plan-dot is-${state}`} title={PLAN_LABEL[state]} />
      <strong>{planTitle(plan)}</strong>
      <small>
        {project && <b style={{ color: projectColor(projects, project.id) }}>{project.name}</b>}
        <span>{plan.tasks.length > 0 ? `${planDone(plan)} of ${plan.tasks.length} done` : plan.orders.length === 1 ? '1 order' : `${plan.orders.length} orders`}</span>
        <time dateTime={plan.createdAt}>{sinceLabel(plan.createdAt)}</time>
      </small>
    </button>
  );
}

interface PageProps {
  plan: ChatPlan;
  projects: Project[];
  run?: AgentRun;
  verticals: EngineeringVertical[];
  onBack: () => void;
  onOpenConversation: (id: string) => void;
  onRepeat: (projectId: string, text: string) => void;
  onTeach: (text: string) => void;
  onStarted: () => void;
  onChanged: (plan: ChatPlan) => void;
  onDelete: (deleted: boolean) => void;
  onToast: (message: string) => void;
}

/** From the request to the result: which steps are behind, which one is now. */
function road(plan: ChatPlan): Array<{ label: string; detail: string; state: 'ok' | 'now' | 'fail' | 'next' }> {
  const state = planState(plan);
  const started = Boolean(plan.runId);
  const count = plan.orders.length;
  const ended = state === 'done' ? 'ok' : state === 'failed' || state === 'stopped' ? 'fail' : 'next';
  return [
    { label: 'Asked', detail: new Date(plan.createdAt).toLocaleString([], { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' }), state: 'ok' },
    { label: 'Planned', detail: state === 'broken' ? 'An order cannot run' : count === 1 ? '1 order' : `${count} orders`, state: state === 'broken' ? 'fail' : 'ok' },
    { label: started ? 'At work' : 'Start', detail: started ? `${planDone(plan)} of ${plan.tasks.length} accepted` : 'Waits for you', state: state === 'working' || state === 'ready' ? 'now' : started ? 'ok' : 'next' },
    { label: ended === 'fail' ? PLAN_LABEL[state] : 'Done', detail: ended === 'ok' ? 'Checked and accepted' : ended === 'fail' ? 'Read why below' : '', state: ended },
  ];
}

function PlanPage({ plan, projects, run, verticals, onBack, onOpenConversation, onRepeat, onTeach, onStarted, onChanged, onDelete, onToast }: PageProps): ReactElement {
  const [editing, setEditing] = useState(false);
  const [tab, setTab] = useState<'orders' | 'swarm'>('orders');
  const [whole, setWhole] = useState(false);
  const [into, setInto] = useState(plan.projectId ?? '');
  const state = planState(plan);
  const project = projects.find((item) => item.id === plan.projectId);
  const workers = useMemo(() => [...new Set(plan.orders.map((text) => readOrder(text).vertical).filter(Boolean))], [plan.orders]);
  const faces = useMemo(() => facesOf(workers, agentFaceType), [workers]);
  const long = plan.request.length > 320 || plan.request.split('\n').length > 4;

  const save = async (orders: string[]): Promise<void> => {
    try {
      const next = await api.updateChatPlan(plan.turnId, { orders });
      onChanged(next);
      setEditing(false);
      onToast(next.valid ? 'The plan is saved.' : 'Saved. One order still cannot run: the reason is on the page.');
    } catch (cause) {
      onToast(why(cause, 'The plan was not saved.'));
    }
  };

  return (
    <article className="kp-plan" aria-label={planTitle(plan)}>
      <div className="kp-plan-bar">
        <button type="button" className="kp-plan-icon kp-plan-back" aria-label="All plans" onClick={onBack}><ArrowLeft size={16} aria-hidden="true" /></button>
        <span className={`kp-plan-state is-${state}`}><i className={`kp-plan-dot is-${state}`} />{plan.deletedAt ? 'Deleted' : PLAN_LABEL[state]}</span>
        {project && <b style={{ color: projectColor(projects, project.id) }}>{project.name}</b>}
        <span className="kp-plan-tools">
          {plan.conversationId && (
            <button type="button" onClick={() => onOpenConversation(plan.conversationId!)}><MessageSquare size={14} aria-hidden="true" /> <span>Open the chat</span></button>
          )}
          {state === 'done' && plan.projectId && (
            <button type="button" title="Make a workflow of it, to run it again" onClick={() => onRepeat(plan.projectId!, [plan.request, ...plan.orders.map((text) => readOrder(text).goal)].filter(Boolean).join('\n\n').slice(0, 1500))}><Repeat size={14} aria-hidden="true" /> <span>Repeat</span></button>
          )}
          {state === 'done' && (
            <button type="button" title="Write a skill from what worked here" onClick={() => onTeach([`Do again, on any project, work like this one, which was accepted.`, plan.request, ...plan.orders].filter(Boolean).join('\n\n').slice(0, 7000))}><GraduationCap size={14} aria-hidden="true" /> <span>Make a skill</span></button>
          )}
          {!plan.runId && !plan.deletedAt && !editing && (
            <button type="button" onClick={() => setEditing(true)}><Pencil size={14} aria-hidden="true" /> <span>Edit</span></button>
          )}
          {plan.deletedAt ? (
            <button type="button" onClick={() => onDelete(false)}><RotateCcw size={14} aria-hidden="true" /> <span>Put back</span></button>
          ) : (
            <button type="button" className="is-danger" disabled={state === 'working'} title={state === 'working' ? 'Stop the workers first' : 'Delete the plan. The chat keeps it.'} onClick={() => onDelete(true)}><Trash2 size={14} aria-hidden="true" /> <span>Delete</span></button>
          )}
        </span>
      </div>

      <h1 className={planTitle(plan).length > 64 ? 'is-long' : undefined}>{planTitle(plan)}</h1>
      <ol className="kp-plan-road" aria-label="How it stands">
        {road(plan).map((step) => (
          <li key={step.label} className={`is-${step.state}`} aria-current={step.state === 'now' ? 'step' : undefined}><strong>{step.label}</strong><small>{step.detail}</small></li>
        ))}
      </ol>

      {plan.request && (
        <section className="kp-plan-asked">
          <h2>What was asked</h2>
          <div className={long && !whole ? 'is-cut' : undefined}><MarkdownView markdown={plan.request} /></div>
          {long && <button type="button" aria-expanded={whole} onClick={() => setWhole(!whole)}>{whole ? 'Show less' : 'Show all'}</button>}
        </section>
      )}

      {run && (
        <div className="kp-ag-segmented kp-plan-tabs" role="tablist" aria-label="The work">
          {(['orders', 'swarm'] as const).map((item) => (
            <button key={item} type="button" role="tab" aria-selected={tab === item} className={`kp-ag-seg-btn ${tab === item ? 'active' : ''}`} onClick={() => setTab(item)}>{item === 'orders' ? 'Orders' : 'Swarm'}</button>
          ))}
        </div>
      )}
      {run && tab === 'swarm' ? (
        <div className="kp-plan-swarm"><Swarm run={run} projects={projects} /></div>
      ) : editing ? (
        <PlanEditor orders={plan.orders} onSave={save} onCancel={() => setEditing(false)} />
      ) : (
        <>
          {plan.problems.length > 0 && (
            <section className="kp-plan-problems" role="alert">
              <strong>It cannot start yet</strong>
              <ul>{[...new Set(plan.problems)].map((problem) => <li key={problem}>{problem}</li>)}</ul>
            </section>
          )}
          {workers.length > 0 && (
            <FacesContext.Provider value={faces}>
              <p className="kp-plan-team">
                {workers.map((id) => <span key={id}><SwarmFace name={id} size={34} tile status={state === 'working' ? 'running' : undefined} />{verticals.find((item) => item.id === id || item.code === id)?.name ?? id.replace(/^v\d+-/, '').replaceAll('-', ' ')}</span>)}
              </p>
            </FacesContext.Provider>
          )}
          <PlanDecisionCard
            orders={plan.orders}
            verticals={verticals}
            progress={plan.tasks.map((task) => ({ taskId: task.taskId, status: task.status, outcome: taskOutcome(task), branch: taskBranch(task), unproven: taskUnproven(task) }))}
            runId={plan.runId ?? undefined}
            projectId={plan.projectId ?? undefined}
            onReviewAgain={onStarted}
            action={!plan.valid || plan.deletedAt ? null : (
              <>
                {!plan.projectId && (
                  <select className="cc-input kp-plan-into" aria-label="Project to work in" value={into} onChange={(event) => setInto(event.target.value)}>
                    <option value="">Choose a project</option>
                    {projects.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}
                  </select>
                )}
                <PlanLaunch projectId={into || undefined} turnId={plan.turnId} goal={planTitle(plan)} orders={plan.orders} autoLaunch={false} onLaunched={onStarted} onToast={onToast} />
              </>
            )}
          />
        </>
      )}
    </article>
  );
}
