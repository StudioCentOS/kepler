import { useEffect, useMemo, useRef, useState, type ReactElement } from 'react';
import { BorderBeam } from 'border-beam';
import { ThinkingOrb } from 'thinking-orbs';
import { Download, Plus, Save, ServerOff, ShieldQuestion, Trash2, Upload, UserRound, Users, UsersRound, X } from 'lucide-react';
import type { Agent, Project, TeamMemberRole, TeamView } from '../../../../shared/commandCenter';
import { ApiError, api } from '../apiClient';
import {
  AffectUiScope,
  Badge,
  Card,
  CardContent,
  CardFooter,
  CardHeader,
  EmptyState,
  Loading,
  SegmentedControl,
  Separator,
  Skeleton,
  useCommandCenterMode,
} from '../../affectui';
import { AgentFace } from '../components/AgentFace';
import { ErrorStateCard } from '../components/UiStates';
import { agentFaceState } from '../agentFace';
import {
  TEAM_ROLE_ORDER,
  countByRole,
  filterMembers,
  formatBudgetCents,
  roleLabel,
  roleTone,
  shownFilter,
  sortMembers,
  validateRosterDraft,
  type RoleFilter,
} from '../teamsRoster';
import { agentSlug } from '../loadout';
import { arrivals, readTeam, settle, writeTeam, type Arrival } from '../teamFile';
import { downloadTextArtifact, safeDownloadFilename } from '../uiPrimitives';
import './teamsView.css';

interface TeamsViewProps {
  projects: Project[];
  agents: Agent[];
}

/** The registry a run pins: who coordinates, who works, who reviews, who watches. */
export function TeamsView({ projects, agents }: TeamsViewProps): ReactElement {
  const [selectedProjectId, setSelectedProjectId] = useState(projects[0]?.id ?? '');
  const [teamView, setTeamView] = useState<TeamView | null>(null);
  const [loading, setLoading] = useState(projects.length > 0);
  const [error, setError] = useState<string | null>(null);
  const [notConfigured, setNotConfigured] = useState(false);
  const [missingTeam, setMissingTeam] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);
  const [roleFilter, setRoleFilter] = useState<RoleFilter>('all');
  const [editing, setEditing] = useState(false);
  const [draftMembers, setDraftMembers] = useState<TeamView['members']>([]);
  const [versionNote, setVersionNote] = useState('Roster updated by project owner');
  const [saving, setSaving] = useState(false);
  const [editError, setEditError] = useState<string | null>(null);
  const [savedNotice, setSavedNotice] = useState<string | null>(null);
  const [arriving, setArriving] = useState<Arrival[] | null>(null);
  const filePicker = useRef<HTMLInputElement | null>(null);

  const availableAgents = teamView?.available_agents ?? [];
  const agentNames = useMemo(
    () => new Map([
      ...agents.map((agent) => [agent.id, agent.name] as const),
      ...availableAgents.map((agent) => [agent.id, agent.name] as const),
    ]),
    [agents, availableAgents],
  );
  const agentsById = useMemo(() => new Map(agents.map((agent) => [agent.id, agent] as const)), [agents]);
  const mode = useCommandCenterMode();

  useEffect(() => {
    if (selectedProjectId && projects.some((project) => project.id === selectedProjectId)) return;
    setSelectedProjectId(projects[0]?.id ?? '');
  }, [projects, selectedProjectId]);

  useEffect(() => {
    setRoleFilter('all');
    setArriving(null);
    setEditError(null);
  }, [selectedProjectId]);

  useEffect(() => {
    if (!selectedProjectId) {
      setTeamView(null);
      setLoading(false);
      setError(null);
      setNotConfigured(false);
      setMissingTeam(false);
      return;
    }

    let active = true;
    setLoading(true);
    setError(null);
    setNotConfigured(false);
    setMissingTeam(false);

    void api
      .getProjectTeam(selectedProjectId)
      .then((view) => {
        if (!active) return;
        setTeamView(view);
        setLoading(false);
      })
      .catch((err: unknown) => {
        if (!active) return;
        setTeamView(null);
        setLoading(false);
        if (err instanceof ApiError && err.status === 501) {
          setNotConfigured(true);
          return;
        }
        if (err instanceof ApiError && err.status === 404) {
          setMissingTeam(true);
          return;
        }
        setError(err instanceof Error ? err.message : 'Unable to load the project team');
      });

    return () => {
      active = false;
    };
  }, [selectedProjectId, reloadKey]);

  const retry = (): void => setReloadKey((key) => key + 1);

  function startEditing(): void {
    if (!teamView) return;
    setDraftMembers(teamView.members.map((member) => ({ ...member })));
    setVersionNote('Roster updated by project owner');
    setEditError(null);
    setSavedNotice(null);
    setEditing(true);
  }

  function exportTeam(): void {
    setEditError(null);
    try {
      const project = projects.find((candidate) => candidate.id === selectedProjectId);
      downloadTextArtifact(safeDownloadFilename(`${project?.name ?? 'project'} team`, 'json'), writeTeam(teamView?.members ?? [], availableAgents), 'application/json');
    } catch (err) {
      setEditError(err instanceof Error ? err.message : 'The team was not saved as a file.');
    }
  }

  async function readFile(file: File | undefined): Promise<void> {
    if (!file) return;
    setEditError(null);
    setSavedNotice(null);
    try {
      if (file.size > 5_000_000) throw new Error('This file is too big for a team.');
      setArriving(arrivals(readTeam(await file.text()), availableAgents));
    } catch (err) {
      setArriving(null);
      setEditError(err instanceof Error ? err.message : 'The file could not be read.');
    }
  }

  async function bringIn(): Promise<void> {
    if (!arriving) return;
    setSaving(true);
    setEditError(null);
    try {
      const members = await settle(arriving, (name, instructions) => api.installAgent({ name, slug: agentSlug(name), instructions }).then(({ id }) => id));
      const view = await api.getProjectTeam(selectedProjectId);
      setTeamView(view);
      setDraftMembers(members);
      setVersionNote('Team brought in from a file');
      setArriving(null);
      setEditing(true);
    } catch (err) {
      setEditError(err instanceof Error ? err.message : 'The team was not brought in.');
    } finally {
      setSaving(false);
    }
  }

  function updateDraftMember(index: number, patch: Partial<TeamView['members'][number]>): void {
    setDraftMembers((current) => current.map((member, memberIndex) =>
      memberIndex === index ? { ...member, ...patch } : member,
    ));
    setEditError(null);
  }

  function addDraftMember(): void {
    const nextAgent = availableAgents.find((candidate) =>
      !draftMembers.some((member) => member.agent_id === candidate.id && member.role === 'worker'),
    );
    if (!nextAgent) {
      setEditError('No unassigned control-plane agent is available. Register or enable an agent first.');
      return;
    }
    setDraftMembers((current) => [
      ...current,
      {
        agent_id: nextAgent.id,
        role: 'worker',
        vertical: '',
        budget_limit_cents: null,
      },
    ]);
    setEditError(null);
  }

  async function saveRoster(): Promise<void> {
    if (!selectedProjectId || !teamView) return;
    const validation = validateRosterDraft(draftMembers);
    if (validation) {
      setEditError(validation);
      return;
    }

    setSaving(true);
    setEditError(null);
    try {
      const updated = await api.updateProjectTeam(selectedProjectId, {
        members: draftMembers,
        note: versionNote.trim() || 'Roster updated by project owner',
      });
      setTeamView({
        ...updated,
        available_agents: teamView.available_agents ?? [],
      });
      setEditing(false);
      setSavedNotice(`Saved team version ${updated.team.current_version}.`);
    } catch (err) {
      setEditError(err instanceof Error ? err.message : 'Could not save the team version');
    } finally {
      setSaving(false);
    }
  }

  const roster = useMemo(() => sortMembers(teamView?.members ?? []), [teamView]);
  const counts = useMemo(() => countByRole(roster), [roster]);
  const filter = shownFilter(roleFilter, counts);
  const visible = useMemo(() => filterMembers(roster, filter), [roster, filter]);

  const filterOptions = [
    { value: 'all' as RoleFilter, label: 'All', count: counts.all },
    ...TEAM_ROLE_ORDER.map((role) => ({
      value: role as RoleFilter,
      label: roleLabel(role),
      count: counts[role],
      disabled: counts[role] === 0,
    })),
  ];

  const showRoster = !loading && !error && !notConfigured && !missingTeam && teamView !== null;

  return (
    <div className="cc-stack-md">
      <section className="cc-panel">
        <div className="cc-panel-head" style={{ flexWrap: 'wrap', gap: 10 }}>
          <div>
            <h2 className="cc-panel-title">Project Team</h2>
            <span className="cc-panel-sub">
              The roster a project pins for its runs: coordinator, workers, reviewers and monitors.
            </span>
          </div>
          <label className="kp-field" style={{ minWidth: 220 }}>
            <span>Project</span>
            <select
              className="cc-select"
              aria-label="Select project team"
              value={selectedProjectId}
              onChange={(event) => setSelectedProjectId(event.target.value)}
              disabled={projects.length === 0}
            >
              {projects.length === 0 ? (
                <option value="">No projects</option>
              ) : (
                projects.map((project) => (
                  <option key={project.id} value={project.id}>
                    {project.name} ({project.key})
                  </option>
                ))
              )}
            </select>
          </label>
        </div>

        <div className="cc-panel-body">
          <AffectUiScope className="kp-team">
            {projects.length === 0 ? (
              <EmptyState
                bare
                icon={<Users size={20} />}
                title="No projects yet"
                text="Create a project first: its team is created with the project."
              />
            ) : loading ? (
              <Loading className="kp-team-grid" label="Loading the project team">
                {[0, 1, 2, 3].map((key) => (
                  <div key={key} className="kp-team-card is-skeleton">
                    <Skeleton width={32} height={32} radius={8} />
                    <Skeleton width="60%" height={13} />
                    <Skeleton width="85%" height={11} />
                    <Skeleton width="40%" height={11} />
                  </div>
                ))}
              </Loading>
            ) : notConfigured ? (
              <EmptyState
                bare
                icon={<ServerOff size={20} />}
                title="Control plane not configured"
                text="The desktop cannot read the project team until KEPLER_CONTROL_PLANE_URL and KEPLER_DESKTOP_CREDENTIAL are set on the local server."
              />
            ) : missingTeam ? (
              <EmptyState
                bare
                icon={<UsersRound size={20} />}
                title="No team for this project yet"
                text="This project has no roster on the control plane. Create the team there and its members show up here."
              />
            ) : error ? (
              <ErrorStateCard message={error} onRetry={retry} />
            ) : !teamView ? (
              <EmptyState
                bare
                icon={<ShieldQuestion size={20} />}
                title="Nothing to show"
                text="The control plane answered with no team. Reload from the project selector."
              />
            ) : roster.length === 0 ? (
              <EmptyState
                bare
                icon={<UserRound size={20} />}
                title="This team has no members"
                text="The team exists but its current version has an empty roster."
              />
            ) : null}

            {showRoster && teamView && (
              <>
                <div className="kp-team-summary">
                  <Badge tone="neutral" dot>
                    Team v{teamView.team.current_version}
                  </Badge>
                  <span className="kp-team-id" title={teamView.team.id}>
                    team {teamView.team.id}
                  </span>
                  <span className="kp-team-id" title={teamView.team.project_id}>
                    project {teamView.team.project_id}
                  </span>
                  {!editing && (
                    <>
                      <button type="button" className="cc-btn cc-btn-sm" onClick={startEditing}>
                        <Users size={14} aria-hidden="true" /> Edit roster
                      </button>
                      <button type="button" className="cc-btn cc-btn-sm" disabled={roster.length === 0} onClick={exportTeam}>
                        <Download size={14} aria-hidden="true" /> Save as a file
                      </button>
                      <button type="button" className="cc-btn cc-btn-sm" onClick={() => filePicker.current?.click()}>
                        <Upload size={14} aria-hidden="true" /> Bring in a team
                      </button>
                      <input
                        ref={filePicker}
                        type="file"
                        hidden
                        accept="application/json,.json"
                        aria-label="Team file"
                        onChange={(event) => { const file = event.target.files?.[0]; event.target.value = ''; void readFile(file); }}
                      />
                    </>
                  )}
                </div>
                {editError && !editing && <p className="kp-team-error" role="alert">{editError}</p>}
                {arriving && !editing && (
                  <section className="kp-team-editor" aria-label="Team from the file">
                    <h3 className="cc-panel-title">This file brings {arriving.length} {arriving.length === 1 ? 'member' : 'members'}</h3>
                    <p className="kp-team-note">Read the instructions of the new ones: they will follow them. The roster changes only when you save it.</p>
                    {arriving.map(({ member, here, name }, index) => (
                      <details key={index}>
                        <summary>{name} · {roleLabel(member.role)} · {here ? 'you have it' : 'new'}</summary>
                        <pre className="kp-team-instructions">{member.instructions || 'No instructions.'}</pre>
                      </details>
                    ))}
                    <div className="kp-team-editor-actions">
                      <button type="button" className="cc-btn cc-btn-sm" disabled={saving} onClick={() => void bringIn()}>
                        {saving ? 'Adding…' : 'Add them and check the roster'}
                      </button>
                      <button type="button" className="cc-btn cc-btn-sm cc-btn-ghost" disabled={saving} onClick={() => setArriving(null)}>Leave it</button>
                    </div>
                  </section>
                )}
                {savedNotice && <p className="kp-team-success" role="status">{savedNotice}</p>}
                {editing && (
                  <section className="kp-team-editor" aria-label="Edit project team roster">
                    <div className="kp-team-editor-head">
                      <div>
                        <h3 className="cc-panel-title">Team builder</h3>
                        <p className="kp-team-note">
                          Saving creates a new immutable roster version. Active and historical runs keep their pinned version.
                        </p>
                      </div>
                      <label className="kp-field kp-team-note-field">
                        <span>Version note</span>
                        <input
                          className="cc-input"
                          value={versionNote}
                          maxLength={500}
                          onChange={(event) => setVersionNote(event.target.value)}
                        />
                      </label>
                    </div>
                    {draftMembers.length === 0 ? (
                      <EmptyState
                        bare
                        icon={<Users size={18} />}
                        title="No team members"
                        text="Add a coordinator and at least one worker to create a valid roster."
                      />
                    ) : (
                      <div className="kp-team-editor-list">
                        {draftMembers.map((member, index) => (
                          <div className="kp-team-editor-row" key={`${member.agent_id}:${member.role}:${index}`}>
                            <label className="kp-field">
                              <span>Agent</span>
                              <select
                                className="cc-select"
                                value={member.agent_id}
                                onChange={(event) => updateDraftMember(index, { agent_id: event.target.value })}
                              >
                                {availableAgents.map((agent) => (
                                  <option key={agent.id} value={agent.id}>
                                    {agent.name} · {agent.runtime}{agent.model ? ` · ${agent.model}` : ''}
                                  </option>
                                ))}
                                {!availableAgents.some((agent) => agent.id === member.agent_id) && (
                                  <option value={member.agent_id}>{agentNames.get(member.agent_id) ?? member.agent_id} · existing member</option>
                                )}
                              </select>
                            </label>
                            <label className="kp-field">
                              <span>Role</span>
                              <select
                                className="cc-select"
                                value={member.role}
                                onChange={(event) => updateDraftMember(index, { role: event.target.value as TeamMemberRole })}
                              >
                                <option value="coordinator">Coordinator</option>
                                <option value="worker">Worker</option>
                                <option value="reviewer">Reviewer</option>
                                <option value="monitor">Monitor</option>
                              </select>
                            </label>
                            <label className="kp-field">
                              <span>Vertical</span>
                              <input
                                className="cc-input"
                                value={member.vertical ?? ''}
                                maxLength={100}
                                placeholder="e.g. backend"
                                onChange={(event) => updateDraftMember(index, { vertical: event.target.value })}
                              />
                            </label>
                            <label className="kp-field">
                              <span>Budget limit (cents)</span>
                              <input
                                className="cc-input cc-mono"
                                type="number"
                                min="0"
                                step="1"
                                value={member.budget_limit_cents ?? ''}
                                placeholder="No limit"
                                onChange={(event) => updateDraftMember(index, {
                                  budget_limit_cents: event.target.value === '' ? null : Number(event.target.value),
                                })}
                              />
                            </label>
                            <button
                              type="button"
                              className="cc-btn cc-btn-sm cc-btn-ghost kp-team-remove"
                              aria-label={`Remove ${agentNames.get(member.agent_id) ?? 'team member'}`}
                              title="Remove member"
                              onClick={() => setDraftMembers((current) => current.filter((_, row) => row !== index))}
                            >
                              <Trash2 size={14} aria-hidden="true" />
                            </button>
                          </div>
                        ))}
                      </div>
                    )}
                    <div className="kp-team-editor-actions">
                      <button
                        type="button"
                        className="cc-btn cc-btn-sm cc-btn-ghost"
                        disabled={availableAgents.length === 0}
                        onClick={addDraftMember}
                      >
                        <Plus size={14} aria-hidden="true" /> Add agent
                      </button>
                      <span className="kp-team-note">
                        {availableAgents.length} eligible control-plane agents
                      </span>
                      <span className="kp-team-editor-spacer" />
                      <button
                        type="button"
                        className="cc-btn cc-btn-sm cc-btn-ghost"
                        disabled={saving}
                        onClick={() => { setEditing(false); setEditError(null); }}
                      >
                        <X size={14} aria-hidden="true" /> Cancel
                      </button>
                      <button
                        type="button"
                        className="cc-btn cc-btn-sm"
                        disabled={saving || availableAgents.length === 0}
                        onClick={() => void saveRoster()}
                      >
                        <Save size={14} aria-hidden="true" /> {saving ? 'Saving…' : 'Save new version'}
                      </button>
                    </div>
                    {editError && <p className="kp-team-error" role="alert">{editError}</p>}
                  </section>
                )}

                <SegmentedControl
                  aria-label="Filter the roster by role"
                  size="sm"
                  options={filterOptions}
                  value={filter}
                  onChange={setRoleFilter}
                />

                <Separator label={`Members · ${visible.length}`} />

                <ul className="kp-team-grid">
                  {visible.map((member) => {
                    const name = agentNames.get(member.agent_id) || 'Unassigned agent';
                    const agent = agentsById.get(member.agent_id);
                    const live = agentFaceState(agent?.status) === 'working';
                    const card = (
                      <Card className="kp-team-card">
                        <CardHeader
                          title={name}
                          description={member.vertical || 'No vertical assigned'}
                          icon={
                            <AgentFace
                              id={member.agent_id || `unassigned:${member.role}:${member.vertical}`}
                              name={name}
                              status={agent?.status}
                              size={40}
                              theme={mode}
                            />
                          }
                          action={<Badge tone={roleTone(member.role)}>{roleLabel(member.role)}</Badge>}
                        />
                        <CardContent>
                          <dl className="kp-team-facts">
                            <dt>Budget</dt>
                            <dd className="cc-mono">{formatBudgetCents(member.budget_limit_cents)}</dd>
                          </dl>
                        </CardContent>
                        <CardFooter>
                          {live ? (
                            <span className="kp-team-live">
                              <ThinkingOrb state="working" size={20} theme={mode} aria-hidden="true" />
                              <span>Working now</span>
                            </span>
                          ) : null}
                          <span className="kp-team-agent-id cc-mono" title={member.agent_id}>
                            {member.agent_id || 'no agent id'}
                          </span>
                        </CardFooter>
                      </Card>
                    );
                    return (
                      <li className="kp-team-item" key={`${member.role}:${member.agent_id}:${member.vertical}`}>
                        {live ? (
                          <BorderBeam
                            className="kp-team-beam"
                            size="pulse-inner"
                            colorVariant="ocean"
                            theme={mode}
                            borderRadius={12}
                          >
                            {card}
                          </BorderBeam>
                        ) : (
                          card
                        )}
                      </li>
                    );
                  })}
                </ul>

                <p className="kp-team-note">
                  A run pins this version. Changing the roster writes a new version, and the orders already dispatched
                  keep the one they started with.
                </p>
              </>
            )}
          </AffectUiScope>
        </div>
      </section>
    </div>
  );
}
