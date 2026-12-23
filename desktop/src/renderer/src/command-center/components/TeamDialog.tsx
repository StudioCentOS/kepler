import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { teamBlocker } from './teamDialogRules';
import { Check, X } from 'lucide-react';
import { useModalFocus } from '../modalFocus';
import type { AgentSkill, EngineeringVertical, Project, TeamAssignableAgent, TeamView } from '../../../../shared/commandCenter';
import type { InstalledPlugin } from '../../../../shared/storeCatalog';
import { api } from '../apiClient';
import { composeInstructions, copyName, copySlug, installedAgents, readCopy, type Loadout } from '../loadout';
import { teamMembers, type TeamChoice } from '../teamChoice';
import { AgentFace } from './AgentFace';
import { FolderPicker } from './FolderPicker';
import { TeamFile } from './TeamFile';

interface TeamDialogProps {
  /** Null to create a project together with its team. */
  project: Project | null;
  verticals: EngineeringVertical[];
  onClose: () => void;
  onSaved: (projectId: string) => void;
}

const LEAD = 'Orchestrator';

/** Name the project, tick the agents, done. The same screen changes a team later. */
export function TeamDialog({ project, verticals, onClose, onSaved }: TeamDialogProps): ReactElement {
  const dialogRef = useModalFocus<HTMLDivElement>();
  const [agents, setAgents] = useState<TeamAssignableAgent[] | null>(null);
  const [name, setName] = useState('');
  const [folder, setFolder] = useState('');
  const [choice, setChoice] = useState<TeamChoice>({ leadId: '', workerIds: [], reviewerId: '' });
  const [before, setBefore] = useState<TeamView['members']>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [created, setCreated] = useState<Project | null>(null);
  const [skills, setSkills] = useState<AgentSkill[]>([]);
  const [plugins, setPlugins] = useState<InstalledPlugin[]>([]);
  const [loadouts, setLoadouts] = useState<Record<string, Loadout>>({});

  useEffect(() => {
    let current = true;
    const load = async (): Promise<void> => {
      const team: TeamView | null = project ? await api.getProjectTeam(project.id) : null;
      const all = (await api.getOrganisationAgents()).agents.filter((a) => a.enabled);
      // Only what was installed from the Market can be given to an agent.
      const [governor, store] = await Promise.all([api.getGovernorSummary(), api.getStorePlugins()]);
      if (!current) return;
      setSkills(governor.skills.filter((skill) => skill.trustStatus === 'approved').sort((a, b) => a.name.localeCompare(b.name)));
      setPlugins(store.plugins.filter((plugin) => plugin.enabled && !plugin.notConnected).sort((a, b) => a.name.localeCompare(b.name)));
      setAgents(all);
      // A member made for this project shows as the agent it was made from, with its ticks.
      const copies = new Map(all.map((agent) => [agent.id, readCopy(agent)]));
      const base = (id: string): string => copies.get(id)?.base ?? id;
      setLoadouts(Object.fromEntries((team?.members ?? []).flatMap((m) => {
        const copy = copies.get(m.agent_id);
        return copy ? [[copy.base, { skills: copy.skills, plugins: copy.plugins }]] : [];
      })));
      setBefore((team?.members ?? []).map((m) => ({ ...m, agent_id: base(m.agent_id) })));
      const of = (role: string): string[] => team?.members.filter((m) => m.role === role).map((m) => base(m.agent_id)) ?? [];
      setChoice({
        leadId: of('coordinator')[0] ?? all.find((a) => a.name === LEAD)?.id ?? all[0]?.id ?? '',
        // The reviewer is ticked too: the list of reviewers offers only the ones that are.
        workerIds: [...of('worker'), ...of('monitor'), ...of('reviewer')],
        reviewerId: of('reviewer')[0] ?? '',
      });
    };
    load().catch((err: unknown) => current && setError(err instanceof Error ? err.message : 'Could not read the agents'));
    return () => {
      current = false;
    };
  }, [project]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);

  const toggle = (id: string): void =>
    setChoice((c) => ({
      ...c,
      workerIds: c.workerIds.includes(id) ? c.workerIds.filter((w) => w !== id) : [...c.workerIds, id],
      reviewerId: c.reviewerId === id ? '' : c.reviewerId,
    }));

  const target = project ?? created;
  const workers = choice.workerIds.filter((id) => id !== choice.leadId && id !== choice.reviewerId);
  const blocker = teamBlocker({ loaded: Boolean(agents), hasProject: Boolean(project), name, workerCount: workers.length });
  const ready = Boolean(agents && choice.leadId && workers.length > 0 && (project || name.trim().length >= 2));

  async function save(event: FormEvent): Promise<void> {
    event.preventDefault();
    if (!ready || busy || !agents) return;
    setBusy(true);
    setError('');
    try {
      let saved = target;
      if (!saved) {
        saved = (await api.createProject({ name: name.trim(), environment: 'development' })).project;
        setCreated(saved);
      }
      // Reading the team once is what creates the project on the control plane.
      await api.getProjectTeam(saved.id);
      const { choice: staffed, roster, of } = await dress(saved.id, saved.name, agents);
      await api.updateProjectTeam(saved.id, { members: teamMembers(staffed, roster, verticals, before.map((m) => ({ ...m, agent_id: of(m.agent_id) }))), note: 'Chosen in Kepler' });
      if (folder) await api.attachLocalRepository({ projectId: saved.id, localPath: folder });
      onSaved(saved.id);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Could not save the team');
    } finally {
      setBusy(false);
    }
  }

  /** Members with skills or plugins join as their own copy for this project. */
  async function dress(projectId: string, projectName: string, all: TeamAssignableAgent[]): Promise<{ choice: TeamChoice; roster: TeamAssignableAgent[]; of: (id: string) => string }> {
    const roster = [...all];
    const worn = new Map<string, string>();
    for (const id of [...workers, ...(choice.reviewerId ? [choice.reviewerId] : [])]) {
      const loadout = loadouts[id];
      const base = all.find((a) => a.id === id);
      if (!base || !loadout || (!loadout.skills.length && !loadout.plugins.length)) continue;
      const mission = verticals.find((v) => v.name === base.name)?.mission;
      const instructions = composeInstructions(base, projectId, loadout, skills, plugins, mission);
      const copy = (await api.installAgent({ name: copyName(base, projectName), slug: copySlug(base, projectId), instructions })).id;
      worn.set(id, copy);
      roster.push({ ...base, id: copy });
    }
    const of = (id: string): string => worn.get(id) ?? id;
    return { choice: { leadId: choice.leadId, workerIds: choice.workerIds.map(of), reviewerId: choice.reviewerId && of(choice.reviewerId) }, roster, of };
  }

  const tick = (agentId: string, kind: keyof Loadout, value: string): void =>
    setLoadouts((all) => {
      const current = all[agentId] ?? { skills: [], plugins: [] };
      const list = current[kind].includes(value) ? current[kind].filter((v) => v !== value) : [...current[kind], value];
      return { ...all, [agentId]: { ...current, [kind]: list } };
    });
  const installed = installedAgents(agents ?? []);
  const members = installed.filter((a) => workers.includes(a.id) || a.id === choice.reviewerId);

  return (
    <div ref={dialogRef} className="kp-team-backdrop" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
      <form className="kp-team-dialog" role="dialog" aria-modal="true" aria-labelledby="kp-team-title" onSubmit={(event) => void save(event)}>
        <header>
          <h2 id="kp-team-title">{project ? `Team of ${project.name}` : 'New project team'}</h2>
          <button type="button" aria-label="Close" onClick={onClose}>
            <X size={16} aria-hidden="true" />
          </button>
        </header>

        {!project && (
          <div className="kp-team-fields">
            <label>
              Project name
              <input autoFocus value={name} onChange={(event) => setName(event.target.value)} placeholder="storefront" />
            </label>
            <div>
              Folder on this computer (optional)
              <FolderPicker value={folder} onChange={(path) => { setFolder(path); if (!name.trim()) setName(path.split('/').pop() ?? ''); }} />
            </div>
          </div>
        )}

        <p className="kp-team-hint">Tick who works on it. {agents?.find((a) => a.id === choice.leadId)?.name ?? LEAD} leads.</p>

        <div className="kp-team-agents">
          {installed.filter((a) => a.id !== choice.leadId).map((agent) => {
            const vertical = verticals.find((v) => v.name === agent.name);
            const on = choice.workerIds.includes(agent.id);
            return (
              <button key={agent.id} type="button" aria-pressed={on} onClick={() => toggle(agent.id)}>
                <AgentFace id={vertical?.id ?? agent.id} name={agent.name} size={34} />
                <span>
                  <strong>{agent.name}</strong>
                  <small>{vertical?.mission ?? agent.runtime}</small>
                </span>
                {on && <Check size={16} aria-hidden="true" />}
              </button>
            );
          })}
          {!agents && !error && <p role="status">Reading the agents…</p>}
        </div>

        {members.length > 0 && (
          <section className="kp-team-loadouts" aria-label="Skills and plugins of each agent">
            <p className="kp-team-hint">What each one carries on this project. Install more in the Market.</p>
            {members.map((agent) => {
              const mine = loadouts[agent.id] ?? { skills: [], plugins: [] };
              return (
                <details key={agent.id}>
                  <summary>
                    {agent.name} <small>{mine.skills.length} skills · {mine.plugins.length} plugins</small>
                  </summary>
                  <div>
                    <fieldset>
                      <legend>Skills</legend>
                      {skills.map((skill) => (
                        <label key={skill.slug} title={skill.description}>
                          <input type="checkbox" checked={mine.skills.includes(skill.slug)} onChange={() => tick(agent.id, 'skills', skill.slug)} /> {skill.name}
                        </label>
                      ))}
                      {skills.length === 0 && <span>No skill installed</span>}
                    </fieldset>
                    <fieldset>
                      <legend>Plugins</legend>
                      {plugins.map((plugin) => (
                        <label key={plugin.id} title={plugin.description}>
                          <input type="checkbox" checked={mine.plugins.includes(plugin.id)} onChange={() => tick(agent.id, 'plugins', plugin.id)} /> {plugin.name}
                        </label>
                      ))}
                      {plugins.length === 0 && <span>No plugin installed</span>}
                    </fieldset>
                  </div>
                </details>
              );
            })}
          </section>
        )}

        {agents && (
          <TeamFile
            title={project?.name ?? (name.trim() || 'new')}
            agents={installed}
            skills={skills}
            members={[...workers, ...(choice.reviewerId ? [choice.reviewerId] : [])].flatMap((id) => {
              const agent = installed.find((a) => a.id === id);
              const role = id === choice.reviewerId ? ('reviewer' as const) : ('worker' as const);
              return agent ? [{ name: agent.name, role, instructions: agent.system_prompt ?? '', skills: loadouts[id]?.skills ?? [] }] : [];
            })}
            onArrived={async (arrived) => {
              setAgents((await api.getOrganisationAgents()).agents.filter((a) => a.enabled));
              const team = arrived.filter((member) => member.here !== choice.leadId);
              setChoice((c) => ({ ...c, workerIds: [...new Set(team.map((member) => member.here))], reviewerId: team.find((member) => member.role === 'reviewer')?.here ?? '' }));
              setLoadouts(Object.fromEntries(team.map((member) => [member.here, { skills: member.skills.filter((slug) => skills.some((skill) => skill.slug === slug)), plugins: [] }])));
            }}
          />
        )}

        <footer>
          {error && <p className="kp-team-error" role="alert">{error}</p>}
          <label>
            Reviewer
            <select value={choice.reviewerId} onChange={(event) => setChoice((c) => ({ ...c, reviewerId: event.target.value }))}>
              <option value="">None</option>
              {installed.filter((a) => choice.workerIds.includes(a.id)).map((a) => (
                <option key={a.id} value={a.id}>{a.name}</option>
              ))}
            </select>
          </label>
          <span>{workers.length} {workers.length === 1 ? 'worker' : 'workers'}</span>
          {blocker && <span className="kp-team-hint" role="status">{blocker}</span>}
          <button type="submit" className="kp-ws-primary" disabled={!ready || busy}>
            {busy ? 'Saving…' : project ? 'Save team' : 'Create team'}
          </button>
        </footer>
      </form>
    </div>
  );
}
