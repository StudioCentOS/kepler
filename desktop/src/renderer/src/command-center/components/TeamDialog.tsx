import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { Check, Plus, Sparkles, X } from 'lucide-react';
import { useModalFocus } from '../modalFocus';
import type { EngineeringVertical, Project, TeamView } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { agentSlug, EMPTY_LOADOUT, installedAgents, SKILLS_MAX, type Loadout } from '../loadout';
import { buildTeam, leadOf, readShelf, ticksOf, ticksOfTeam, type Shelf, type TeamProposal } from '../teamBuild';
import type { TeamChoice } from '../teamChoice';
import { teamBlocker } from './teamDialogRules';
import { AgentFace } from './AgentFace';
import { FolderPicker } from './FolderPicker';
import { TeamFile } from './TeamFile';
import { useMachines } from '../useMachines';

interface TeamDialogProps {
  /** Null to create a project together with its team. */
  project: Project | null;
  verticals: EngineeringVertical[];
  onClose: () => void;
  onSaved: (projectId: string) => void;
}

const NO_ONE: TeamChoice = { leadId: '', workerIds: [], reviewerId: '' };
const counted = (n: number, what: string): string => `${n} ${what}${n === 1 ? '' : 's'}`;
const said = (err: unknown, otherwise: string): string => (err instanceof Error ? err.message : otherwise);

/** A project and its team: chosen by Kepler, or made by the owner in every detail. */
export function TeamDialog({ project, verticals, onClose, onSaved }: TeamDialogProps): ReactElement {
  const dialogRef = useModalFocus<HTMLDivElement>();
  const [byKepler, setByKepler] = useState(!project);
  const [shelf, setShelf] = useState<Shelf | null>(null);
  const [name, setName] = useState('');
  const [folder, setFolder] = useState('');
  const [machine, setMachine] = useState('');
  const machines = useMachines();
  const [purpose, setPurpose] = useState('');
  const [choice, setChoice] = useState<TeamChoice>(NO_ONE);
  const [loadouts, setLoadouts] = useState<Record<string, Loadout>>({});
  const [before, setBefore] = useState<TeamView['members']>([]);
  const [models, setModels] = useState<string[]>([]);
  const [doing, setDoing] = useState('');
  const [error, setError] = useState('');
  const [created, setCreated] = useState<Project | null>(null);
  const [proposal, setProposal] = useState<TeamProposal | null>(null);
  const [ready, setReady] = useState(false);
  const [search, setSearch] = useState('');
  const [draft, setDraft] = useState<{ name: string; instructions: string } | null>(null);

  useEffect(() => {
    let current = true;
    const load = async (): Promise<void> => {
      const team = project ? await api.getProjectTeam(project.id) : null;
      const read = await readShelf();
      if (!current) return;
      setShelf(read);
      if (!team) return setChoice({ ...NO_ONE, leadId: leadOf(read.agents) });
      const ticks = ticksOfTeam(team, read.agents);
      setChoice(ticks.choice);
      setLoadouts(ticks.loadouts);
      setBefore(ticks.before);
    };
    load().catch((err: unknown) => current && setError(said(err, 'Could not read the agents')));
    // Only a help while writing the name of a model: without it the name is written by hand.
    api.chatOptions().then((options) => current && setModels(options.clis.find((cli) => cli.id === 'opencode')?.models ?? []), () => undefined);
    return () => {
      current = false;
    };
  }, [project]);

  const target = project ?? created;
  // A project just made is there: closing the window opens it instead of forgetting it.
  const leave = (): void => (created ? onSaved(created.id) : onClose());
  useEffect(() => {
    const onKey = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') leave();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

  const installed = installedAgents(shelf?.agents ?? []);
  const workers = choice.workerIds.filter((id) => id !== choice.leadId && id !== choice.reviewerId);
  const blocker = teamBlocker({ loaded: Boolean(shelf), hasProject: Boolean(target), name, workerCount: workers.length, byKepler });
  const members = installed.filter((a) => workers.includes(a.id) || a.id === choice.reviewerId);
  const nameOf = (id: string): string => installed.find((a) => a.id === id)?.name ?? 'Agent';

  const toggle = (id: string): void =>
    setChoice((c) => ({
      ...c,
      workerIds: c.workerIds.includes(id) ? c.workerIds.filter((w) => w !== id) : [...c.workerIds, id],
      reviewerId: c.reviewerId === id ? '' : c.reviewerId,
    }));
  const wear = (agentId: string, change: Partial<Loadout>): void => setLoadouts((all) => ({ ...all, [agentId]: { ...EMPTY_LOADOUT, ...all[agentId], ...change } }));
  /** The ticked ones first, then what the words of the search find. */
  const shown = <T extends { name: string; description: string }>(all: T[], ticked: (item: T) => boolean): T[] => {
    const words = search.toLowerCase().split(/\s+/).filter(Boolean);
    const found = (item: T): boolean => words.every((word) => `${item.name} ${item.description}`.toLowerCase().includes(word));
    return [...all.filter(ticked), ...all.filter((item) => !ticked(item) && found(item))];
  };
  const tick = (agentId: string, kind: 'skills' | 'plugins', value: string): void => {
    const list = (loadouts[agentId] ?? EMPTY_LOADOUT)[kind];
    wear(agentId, { [kind]: list.includes(value) ? list.filter((v) => v !== value) : [...list, value] });
  };

  /** One thing at a time, said on the button while it lasts. */
  async function during(what: string, work: () => Promise<void>): Promise<void> {
    if (doing) return;
    setDoing(what);
    setError('');
    try {
      await work();
    } catch (err) {
      setError(said(err, 'Could not save the team'));
    } finally {
      setDoing('');
    }
  }

  async function save(at: Shelf, team: TeamChoice, wearing: Record<string, Loadout>, note: string): Promise<string> {
    let saved = target;
    if (!saved) {
      saved = (await api.createProject({ name: name.trim(), description: purpose.trim() || undefined, environment: 'development' })).project;
      setCreated(saved);
    }
    // Reading the team once is what creates the project on the control plane.
    await api.getProjectTeam(saved.id);
    await buildTeam(saved, team, wearing, at, verticals, before, note);
    const place = folder.trim();
    if (place && !machine) await api.attachLocalRepository({ projectId: saved.id, localPath: place });
    // Agents started from the Agents page work where the project lives.
    if (place) await api.updateProject(saved.id, { home: { machine, folder: place } });
    return saved.id;
  }

  async function propose(): Promise<{ found: TeamProposal; ticks: ReturnType<typeof ticksOf> }> {
    const found = await api.proposeTeam({ name: target?.name ?? name.trim(), purpose: purpose.trim() || (project?.description ?? ''), folder: machine ? '' : folder });
    const ticks = ticksOf(found, choice.leadId);
    setChoice(ticks.choice);
    setLoadouts(ticks.loadouts);
    setProposal(found);
    return { found, ticks };
  }

  const submit = (event: FormEvent): void => {
    event.preventDefault();
    if (!shelf || blocker || !choice.leadId) return;
    if (!byKepler) return void during('Saving…', async () => onSaved(await save(shelf, choice, loadouts, 'Chosen by the owner')));
    void during('Choosing the team…', async () => {
      const { ticks } = await propose();
      await save(shelf, ticks.choice, ticks.loadouts, 'Chosen by Kepler');
      setReady(true);
    });
  };

  const addAgent = (): void =>
    void during('Adding…', async () => {
      if (!draft) return;
      const { id } = await api.installAgent({ name: draft.name.trim(), slug: agentSlug(draft.name), instructions: draft.instructions.trim() });
      setShelf(await readShelf());
      setChoice((c) => ({ ...c, workerIds: [...new Set([...c.workerIds, id])] }));
      setDraft(null);
    });

  const team = proposal && [...proposal.workers.map((m) => ({ ...m, reviews: false })), ...(proposal.reviewer ? [{ ...proposal.reviewer, reviews: true }] : [])];
  const carried = (m: { skills: string[]; plugins: string[] }): string =>
    [...m.skills.map((slug) => shelf?.skills.find((s) => s.slug === slug)?.name ?? slug), ...m.plugins.map((id) => shelf?.plugins.find((p) => p.id === id)?.name ?? id)].join(', ');

  return (
    <div ref={dialogRef} className="kp-team-backdrop" onMouseDown={(event) => event.target === event.currentTarget && !doing && leave()}>
      <form className="kp-team-dialog" role="dialog" aria-modal="true" aria-labelledby="kp-team-title" aria-busy={Boolean(doing)} onSubmit={submit}>
        <header>
          <h2 id="kp-team-title">{ready && target ? `${target.name} is ready` : target ? `Team of ${target.name}` : 'New project'}</h2>
          <button type="button" aria-label="Close" onClick={leave}>
            <X size={16} aria-hidden="true" />
          </button>
        </header>

        {!target && (
          <fieldset className="kp-team-ways">
            <legend>Who chooses the team?</legend>
            <label>
              <input type="radio" name="way" checked={byKepler} onChange={() => setByKepler(true)} />
              <span><strong>Kepler chooses</strong> Say what you want. Kepler picks the agents, their skills and plugins, and who reviews.</span>
            </label>
            <label>
              <input type="radio" name="way" checked={!byKepler} onChange={() => setByKepler(false)} />
              <span><strong>I choose</strong> You decide every agent: skills, plugins, model and instructions.</span>
            </label>
          </fieldset>
        )}

        {!target && (
          <div className="kp-team-fields">
            <label>
              Project name
              <input autoFocus value={name} onChange={(event) => setName(event.target.value)} placeholder="storefront" />
            </label>
            {machines.length > 0 && (
              <label>
                Where it lives
                <select className="cc-select" value={machine} onChange={(event) => { setMachine(event.target.value); setFolder(''); }}>
                  <option value="">This computer</option>
                  {machines.map((one) => <option key={one} value={one}>{one}</option>)}
                </select>
              </label>
            )}
            {machine ? (
              <label>
                Folder on the server
                <input value={folder} onChange={(event) => setFolder(event.target.value)} placeholder="/home/me/shop" autoComplete="off" spellCheck={false} required pattern="/.+" title="The whole path, from the first /" />
              </label>
            ) : (
              <div className="kp-team-folder">
                Folder on this computer (optional)
                <FolderPicker value={folder} onChange={(path) => { setFolder(path); if (!name.trim()) setName(path.split('/').pop() ?? ''); }} />
              </div>
            )}
          </div>
        )}

        {!target && byKepler && (
          <label>
            What do you want from it?
            <textarea rows={3} maxLength={1000} value={purpose} onChange={(event) => setPurpose(event.target.value)} placeholder="A shop where people order bread and pay when they pick it up" />
          </label>
        )}

        {ready && proposal && team && (
          <section className="kp-team-made" aria-label="The team">
            <p role="status">{proposal.by_model ? proposal.summary : 'No model answered, so Kepler chose from the files of the project. You can change the team at any time.'}</p>
            <ul>
              {team.map((m) => (
                <li key={m.agent_id}>
                  <AgentFace id={verticals.find((v) => v.name === nameOf(m.agent_id))?.id ?? m.agent_id} name={nameOf(m.agent_id)} size={34} />
                  <div>
                    <strong>{nameOf(m.agent_id)}{m.reviews ? ' · reviews' : ''}</strong>
                    <p>{m.why}</p>
                    {carried(m) && <small>With {carried(m)}</small>}
                  </div>
                </li>
              ))}
            </ul>
          </section>
        )}

        {!byKepler && !ready && (
          <>
            <div className="kp-team-tools">
              <p className="kp-team-hint">Tick who works on it. {nameOf(choice.leadId)} leads.</p>
              <button type="button" disabled={!shelf || Boolean(doing) || (!target && name.trim().length < 2)} onClick={() => void during('Choosing the team…', async () => void (await propose()))}>
                <Sparkles size={14} aria-hidden="true" /> Start from Kepler's choice
              </button>
              <button type="button" onClick={() => setDraft(draft ? null : { name: '', instructions: '' })} aria-expanded={Boolean(draft)}>
                <Plus size={14} aria-hidden="true" /> New agent
              </button>
            </div>

            {draft && (
              <section className="kp-team-draft" aria-label="New agent">
                <label>
                  Name
                  <input value={draft.name} maxLength={80} onChange={(event) => setDraft({ ...draft, name: event.target.value })} placeholder="Payments expert" />
                </label>
                <label>
                  Instructions
                  <textarea rows={4} maxLength={20000} value={draft.instructions} onChange={(event) => setDraft({ ...draft, instructions: event.target.value })} placeholder="What it is good at, what it must always do, what it must never do" />
                </label>
                <button type="button" disabled={Boolean(doing) || draft.name.trim().length < 2 || !draft.instructions.trim()} onClick={addAgent}>Add to the team</button>
              </section>
            )}

            <div className="kp-team-agents">
              {installed.filter((a) => a.id !== choice.leadId).map((agent) => {
                const vertical = verticals.find((v) => v.name === agent.name);
                const on = choice.workerIds.includes(agent.id);
                return (
                  <button key={agent.id} type="button" aria-pressed={on} onClick={() => toggle(agent.id)}>
                    <AgentFace id={vertical?.id ?? agent.id} name={agent.name} size={34} />
                    <span>
                      <strong>{agent.name}</strong>
                      <small>{vertical?.mission ?? agent.system_prompt ?? agent.runtime}</small>
                    </span>
                    {on && <Check size={16} aria-hidden="true" />}
                  </button>
                );
              })}
              {!shelf && !error && <p role="status">Reading the agents…</p>}
            </div>
          </>
        )}

        {!byKepler && !ready && shelf && members.length > 0 && (
          <section className="kp-team-loadouts" aria-label="What each agent carries">
            <p className="kp-team-hint">What each one carries on this project only: up to {SKILLS_MAX} skills, plugins, a model and your instructions. Install more in the Market.</p>
            <input type="search" value={search} onChange={(event) => setSearch(event.target.value)} aria-label="Find a skill or a plugin" placeholder={`Find among ${shelf.skills.length} skills and ${shelf.plugins.length} plugins`} />
            <datalist id="kp-team-models">{models.map((model) => <option key={model} value={model} />)}</datalist>
            {members.map((agent) => {
              const mine = loadouts[agent.id] ?? EMPTY_LOADOUT;
              const full = mine.skills.length >= SKILLS_MAX;
              return (
                <details key={agent.id}>
                  <summary>
                    {agent.name} <small>{counted(mine.skills.length, 'skill')} · {counted(mine.plugins.length, 'plugin')}{mine.model.trim() && ` · ${mine.model.trim()}`}{mine.notes.trim() && ' · own instructions'}</small>
                  </summary>
                  <div>
                    <fieldset>
                      <legend>Skills</legend>
                      {shown(shelf.skills, (skill) => mine.skills.includes(skill.slug)).map((skill) => (
                        <label key={skill.slug} title={skill.description}>
                          <input type="checkbox" checked={mine.skills.includes(skill.slug)} disabled={full && !mine.skills.includes(skill.slug)} onChange={() => tick(agent.id, 'skills', skill.slug)} /> {skill.name}
                        </label>
                      ))}
                      {shelf.skills.length === 0 && <span>No skill installed</span>}
                    </fieldset>
                    <fieldset>
                      <legend>Plugins</legend>
                      {shown(shelf.plugins, (plugin) => mine.plugins.includes(plugin.id)).map((plugin) => (
                        <label key={plugin.id} title={plugin.description}>
                          <input type="checkbox" checked={mine.plugins.includes(plugin.id)} onChange={() => tick(agent.id, 'plugins', plugin.id)} /> {plugin.name}
                        </label>
                      ))}
                      {shelf.plugins.length === 0 && <span>No plugin installed</span>}
                    </fieldset>
                    <label className="kp-team-line">
                      Model
                      <input list="kp-team-models" value={mine.model} onChange={(event) => wear(agent.id, { model: event.target.value })} placeholder="Kepler chooses" />
                    </label>
                    <label className="kp-team-line">
                      Instructions for this project
                      <textarea rows={3} maxLength={10000} value={mine.notes} onChange={(event) => wear(agent.id, { notes: event.target.value })} placeholder="Added to what this agent already knows" />
                    </label>
                  </div>
                </details>
              );
            })}
          </section>
        )}

        {!byKepler && !ready && shelf && (
          <TeamFile
            title={target?.name ?? (name.trim() || 'new')}
            agents={installed}
            skills={shelf.skills}
            members={[...workers, ...(choice.reviewerId ? [choice.reviewerId] : [])].flatMap((id) => {
              const agent = installed.find((a) => a.id === id);
              const role = id === choice.reviewerId ? ('reviewer' as const) : ('worker' as const);
              return agent ? [{ name: agent.name, role, instructions: agent.system_prompt ?? '', skills: loadouts[id]?.skills ?? [] }] : [];
            })}
            onArrived={async (arrived) => {
              setShelf(await readShelf());
              const came = arrived.filter((member) => member.here !== choice.leadId);
              setChoice((c) => ({ ...c, workerIds: [...new Set(came.map((member) => member.here))], reviewerId: came.find((member) => member.role === 'reviewer')?.here ?? '' }));
              setLoadouts(Object.fromEntries(came.map((member) => [member.here, { ...EMPTY_LOADOUT, skills: member.skills.filter((slug) => shelf.skills.some((skill) => skill.slug === slug)).slice(0, SKILLS_MAX) }])));
            }}
          />
        )}

        <footer>
          {error && <p className="kp-team-error" role="alert">{error}</p>}
          {ready && created ? (
            <>
              <button type="button" className="kp-team-change" onClick={() => { setReady(false); setByKepler(false); }}>Change it</button>
              <button type="button" className="kp-ws-primary" autoFocus onClick={() => onSaved(created.id)}>Start</button>
            </>
          ) : (
            <>
              {!byKepler && (
                <label>
                  Reviewer
                  <select value={choice.reviewerId} onChange={(event) => setChoice((c) => ({ ...c, reviewerId: event.target.value }))}>
                    <option value="">None</option>
                    {installed.filter((a) => choice.workerIds.includes(a.id)).map((a) => (
                      <option key={a.id} value={a.id}>{a.name}</option>
                    ))}
                  </select>
                </label>
              )}
              {!byKepler && <span>{counted(workers.length, 'worker')}</span>}
              {doing && byKepler
                ? <span className="kp-team-hint" role="status">Kepler is reading the project and choosing. It can take a minute.</span>
                : blocker && <span className="kp-team-hint" role="status">{blocker}</span>}
              <button type="submit" className="kp-ws-primary" disabled={!shelf || !choice.leadId || Boolean(blocker) || Boolean(doing)}>
                {doing || (target ? 'Save team' : 'Create project')}
              </button>
            </>
          )}
        </footer>
      </form>
    </div>
  );
}
