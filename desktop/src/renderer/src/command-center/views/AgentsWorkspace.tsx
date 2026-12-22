import { useEffect, useRef, useState, type FormEvent, type ReactElement, type ReactNode } from 'react';
import { ArrowUp, ChevronRight, FolderPlus, Plus, Search, Square } from 'lucide-react';
import type { EngineeringVertical, HerdrControlKey, HerdrSession, Project, Task, TeamView } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { AgentFace } from '../components/AgentFace';
import { TeamDialog } from '../components/TeamDialog';
import { shownName } from '../loadout';
import { projectColor } from '../projectColor';
import { sessionLabel, sessionText } from '../liveSessions';
import { organisationGroups, rosterGroups, type RosterGroup, type RosterMember } from '../teamRoster';
import { forgetSession, useLiveSessions, useOpenSessionRequest } from '../useLiveSessions';

interface AgentsWorkspaceProps {
  projects: Project[];
  tasks: Task[];
  focusedProjectId?: string;
  verticals: EngineeringVertical[];
  /** The section switcher shown beside the title. */
  nav: ReactNode;
  onAsk: (projectId: string, verticalId: string, text: string) => void;
  onChanged: () => void;
  onAddAgents: () => void;
}

interface Section {
  id: string;
  name: string;
  groups: RosterGroup[];
}


const TASK_LABEL: Record<string, string> = {
  backlog: 'Backlog',
  todo: 'To do',
  in_progress: 'Working',
  review: 'In review',
  blocked: 'Blocked',
  done: 'Done',
};

/** Each project is a team: the list on the left, a conversation with one of its agents on the right. */
export function AgentsWorkspace({ projects, tasks, focusedProjectId, verticals, nav, onAsk, onChanged, onAddAgents }: AgentsWorkspaceProps): ReactElement {
  const [teams, setTeams] = useState<Record<string, TeamView | null>>({});
  const [organisation, setOrganisation] = useState<RosterGroup[]>([]);
  const [error, setError] = useState('');
  const [query, setQuery] = useState('');
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const [selected, setSelected] = useState<{ projectId: string; agentId: string } | null>(null);
  const [draft, setDraft] = useState('');
  const sessions = useLiveSessions().filter((s) => projects.some((p) => p.id === s.projectId));
  // The team being created or changed: a project, 'new', or nothing.
  const [editing, setEditing] = useState<Project | 'new' | null>(null);
  const [revision, setRevision] = useState(0);
  // What the person picked: a running session, or an agent of a team. Until they pick, the busiest one.
  const [picked, setPicked] = useState<string | null>(null);
  useOpenSessionRequest(setPicked);
  const output = useRef<HTMLPreElement>(null);
  const projectIds = projects.map((p) => p.id).join(',');

  useEffect(() => {
    let current = true;
    setError('');
    if (!projectIds) {
      api
        .getOrganisationAgents()
        .then((next) => current && setOrganisation(organisationGroups(next.agents, verticals)))
        .catch((err: unknown) => current && setError(err instanceof Error ? err.message : 'Could not read the agents'));
    }
    for (const id of projectIds ? projectIds.split(',') : []) {
      // The first read of a project can race its creation on the control plane, so it gets a second try.
      api
        .getProjectTeam(id)
        .catch(() => new Promise((resolve) => window.setTimeout(resolve, 1500)).then(() => api.getProjectTeam(id)))
        .then((view) => {
          const all = view.available_agents ?? [];
          // A copy made for the project reads as the agent it was made from.
          const named = { ...view, available_agents: all.map((a) => ({ ...a, name: shownName(a, all) })) };
          if (current) setTeams((prev) => ({ ...prev, [id]: named }));
        })
        .catch(() => current && setTeams((prev) => ({ ...prev, [id]: null })));
    }
    return () => {
      current = false;
    };
  }, [projectIds, verticals, revision]);

  const sections: Section[] = projects.length
    ? [...projects]
        .sort((a, b) => Number(b.id === focusedProjectId) - Number(a.id === focusedProjectId) || a.name.localeCompare(b.name))
        .map((p) => ({ id: p.id, name: p.name, groups: teams[p.id] ? rosterGroups(teams[p.id]!, verticals) : [] }))
    : [{ id: '', name: 'Organisation', groups: organisation }];

  const openSection = sections.find((s) => s.id === selected?.projectId) ?? sections[0];
  const members = openSection?.groups.flatMap((g) => g.members) ?? [];
  const agent: RosterMember | undefined = members.find((m) => m.id === selected?.agentId) ?? members[0];
  const project = projects.find((p) => p.id === openSection?.id);
  const work = project
    ? tasks.filter((t) => t.projectId === project.id).sort((a, b) => b.updatedAt.localeCompare(a.updatedAt)).slice(0, 6)
    : [];
  const needle = query.trim().toLowerCase();
  const isOpen = (id: string, index: number): boolean => Boolean(needle) || (open[id] ?? (selected ? id === selected.projectId : index === 0 || sections.length <= 2));

  const session = sessions.find((s) => s.id === picked) ?? (selected ? undefined : sessions[0]);
  const sessionName = (s: HerdrSession): string => verticals.find((v) => v.id === s.verticalId)?.name ?? s.title;
  const shown = session ? sessionText(session) : '';

  useEffect(() => {
    const box = output.current;
    if (box) box.scrollTop = box.scrollHeight;
  }, [shown, session?.id]);

  function fail(err: unknown): void {
    setError(err instanceof Error ? err.message : 'The session did not take it');
  }

  function send(event: FormEvent): void {
    event.preventDefault();
    const text = draft.trim();
    if (!text) return;
    setError('');
    if (session) api.sendHerdrSessionPrompt(session.id, text).then(() => setDraft(''), fail);
    else if (project && agent) {
      onAsk(project.id, agent.vertical, text);
      setDraft('');
    }
  }

  function press(key: HerdrControlKey): void {
    if (session) api.sendHerdrKeys(session.id, key).catch(fail);
  }

  function stop(): void {
    if (session && window.confirm(`Stop ${sessionName(session)}? Its terminal closes.`))
      api.stopHerdrSession(session.id).then(() => forgetSession(session.id), fail);
  }

  return (
    <div className="kp-ws">
      <header className="kp-ws-top">
        <h1>Teams</h1>
        {nav}
      </header>

      <aside className="kp-ws-list" aria-label="Teams by project">
        <button type="button" className="kp-ws-new" onClick={() => setEditing('new')}>
          <Plus size={15} aria-hidden="true" />
          New team
        </button>

        <label className="kp-ws-search">
          <Search size={15} aria-hidden="true" />
          <input type="search" aria-label="Search agents" placeholder="Search" value={query} onChange={(event) => setQuery(event.target.value)} />
        </label>

        {sessions.length > 0 && (
          <section aria-label="Running now">
            <h2 className="kp-ws-label">Running now</h2>
            {sessions
              .filter((s) => sessionName(s).toLowerCase().includes(needle))
              .map((s) => (
                <button key={s.id} type="button" className="kp-ws-row" aria-current={s.id === session?.id ? 'true' : undefined} onClick={() => setPicked(s.id)}>
                  <span className="kp-ws-face"><AgentFace id={s.verticalId || s.id} name={sessionName(s)} size={38} theme="dark" status={s.state === 'running' ? 'running' : undefined} /></span>
                  <span>
                    <strong>{sessionName(s)}</strong>
                    <small data-state={s.state}>{sessionLabel(s.state)} · {s.cliName}</small>
                  </span>
                </button>
              ))}
          </section>
        )}

        {sections.map((section, index) => {
          const rows = section.groups.flatMap((g) => g.members).filter((m) => m.name.toLowerCase().includes(needle));
          const all = section.groups.reduce((sum, g) => sum + g.members.length, 0);
          const expanded = isOpen(section.id, index);
          return (
            <section key={section.id || 'organisation'}>
              <button type="button" className="kp-ws-project" aria-expanded={expanded} onClick={() => setOpen({ ...open, [section.id]: !expanded })}>
                <i style={{ background: projectColor(projects, section.id), color: 'var(--cc-bg)' }} aria-hidden="true">{section.name.charAt(0).toUpperCase()}</i>
                <strong>{section.name}</strong>
                <small>{all || ''}</small>
                <ChevronRight size={14} aria-hidden="true" />
              </button>
              {expanded &&
                rows.map((member) => {
                  const active = !session && section.id === openSection?.id && member.id === agent?.id;
                  return (
                    <button
                      key={member.id}
                      type="button"
                      className="kp-ws-row"
                      aria-current={active ? 'true' : undefined}
                      onClick={() => {
                        setPicked(null);
                        setSelected({ projectId: section.id, agentId: member.id });
                      }}
                    >
                      <span className="kp-ws-face"><AgentFace id={member.vertical || member.id} name={member.name} size={38} theme="dark" /></span>
                      <span>
                        <strong>{member.name}</strong>
                        <small>{member.enabled ? member.roleLabel : 'Turned off'}</small>
                      </span>
                    </button>
                  );
                })}
              {expanded && project && teams[section.id] === null && <p className="kp-ws-note">Could not read this team.</p>}
            </section>
          );
        })}
        {error && <p className="kp-ws-note" role="alert">{error}</p>}
      </aside>

      <section className="kp-ws-talk" aria-label={session ? sessionName(session) : (agent?.name ?? 'Agent')}>
        {session ? (
          <>
            <header>
              <span className="kp-ws-face"><AgentFace id={session.verticalId || session.id} name={sessionName(session)} size={30} theme="dark" /></span>
              <h2>{sessionName(session)}</h2>
              <em data-state={session.state}>{sessionLabel(session.state)}</em>
              <span>{session.cliName} · {session.repositoryFullName ?? session.workingDirectory}</span>
              <button type="button" onClick={stop}>
                <Square size={13} aria-hidden="true" /> Stop
              </button>
            </header>
            <pre ref={output} className="kp-ws-output" tabIndex={0} aria-label="Output">{shown || 'Nothing printed yet.'}</pre>
            {session.state === 'awaiting_input' && (
              <div className="kp-ws-decide">
                <strong>Waiting for you</strong>
                <button type="button" className="kp-ws-primary" onClick={() => press('enter')}>Confirm</button>
                <button type="button" onClick={() => press('esc')}>Cancel</button>
              </div>
            )}
            {error && <p className="kp-ws-note" role="alert">{error}</p>}
            <form className="kp-ws-compose" onSubmit={send}>
              <input aria-label={`Reply to ${sessionName(session)}`} placeholder={`Reply to ${sessionName(session)}…`} value={draft} onChange={(event) => setDraft(event.target.value)} />
              <button type="submit" className="kp-ws-primary" aria-label="Send" disabled={!draft.trim()}>
                <ArrowUp size={16} aria-hidden="true" />
              </button>
            </form>
          </>
        ) : (
          <>
            {agent && (
              <header>
                <span className="kp-ws-face"><AgentFace id={agent.vertical || agent.id} name={agent.name} size={30} theme="dark" /></span>
                <h2>{agent.name}</h2>
                <em>{agent.roleLabel}</em>
                <span>{project ? project.name : 'No project'} · {agent.runtime}{agent.model ? ` · ${agent.model}` : ''}</span>
                {project && <button type="button" onClick={() => setEditing(project)}>Edit team</button>}
                {project && <button type="button" onClick={onAddAgents}>Add agents</button>}
              </header>
            )}

            <div className="kp-ws-feed">
              {agent && (
                <div className="kp-ws-intro">
                  <span><AgentFace id={agent.vertical || agent.id} name={agent.name} size={72} theme="dark" /></span>
                  <h3>{agent.name}</h3>
                  <p>{agent.mission || (agent.roleLabel === 'Lead' ? 'Reads the project, writes the plan and hands the work to the team.' : 'Ready for work on this team.')}</p>
                </div>
              )}
              {work.map((task) => (
                <article key={task.id} className="kp-ws-card">
                  <span data-status={task.status}>{TASK_LABEL[task.status] ?? task.status}</span>
                  <strong>{task.title}</strong>
                  <small>{task.key}</small>
                </article>
              ))}
              {!projects.length && (
                <div className="kp-ws-empty">
                  <p>Your agents are ready. Create a project and tick who works on it.</p>
                  <button type="button" className="kp-ws-primary" onClick={() => setEditing('new')}>
                    <FolderPlus size={16} aria-hidden="true" />
                    Create the first team
                  </button>
                </div>
              )}
            </div>

            {project && agent && (
              <form className="kp-ws-compose" onSubmit={send}>
                <input aria-label={`Ask ${agent.name}`} placeholder={`Ask ${agent.name} about ${project.name}…`} value={draft} onChange={(event) => setDraft(event.target.value)} />
                <button type="submit" className="kp-ws-primary" aria-label="Send" disabled={!draft.trim()}>
                  <ArrowUp size={16} aria-hidden="true" />
                </button>
              </form>
            )}
          </>
        )}
      </section>

      {editing && (
        <TeamDialog
          project={editing === 'new' ? null : editing}
          verticals={verticals}
          onClose={() => setEditing(null)}
          onSaved={(projectId) => {
            setEditing(null);
            setRevision((n) => n + 1);
            setSelected({ projectId, agentId: '' });
            setPicked(null);
            setOpen((prev) => ({ ...prev, [projectId]: true }));
            onChanged();
          }}
        />
      )}
    </div>
  );
}
