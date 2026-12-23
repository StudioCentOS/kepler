// Project / Team / Agent in the top bar: where you are, and one click to anywhere nearby.
import { projectColor } from '../projectColor';
import { useCallback, useEffect, useState, type ReactElement } from 'react';
import { ChevronDown } from 'lucide-react';
import type { Project } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { agentMenu, defaultMember, projectMenu, teamMenu, type ContextActions, type ContextTarget, type ContextTeams } from '../contextMenu';
import { AgentFace } from './AgentFace';
import { CascadeMenu } from './CascadeMenu';

export interface ContextBarProps {
  projects: Project[];
  activeProjectId: string | null;
  onSelectProject: (projectId: string) => void;
  onOpenTarget: (target: ContextTarget) => void;
  /** False where the screen picks the agent itself, as the chat composer does. */
  agentPicker?: boolean;
}

type Crumb = 'project' | 'team' | 'agent';

export function ContextBar({ projects, activeProjectId, onSelectProject, onOpenTarget, agentPicker = true }: ContextBarProps): ReactElement | null {
  const [teams, setTeams] = useState<ContextTeams>({});
  const [selectedAgents, setSelectedAgents] = useState<Record<string, string>>({});
  const [open, setOpen] = useState<{ crumb: Crumb; anchor: HTMLElement } | null>(null);

  const project = projects.find((candidate) => candidate.id === activeProjectId) ?? projects[0];
  const projectId = project?.id;

  const loadTeam = useCallback(async (id: string): Promise<void> => {
    try {
      const view = await api.getProjectTeam(id);
      const names = new Map((view.available_agents ?? []).map((agent) => [agent.id, agent]));
      setTeams((current) => ({
        ...current,
        [id]: view.members.map((member) => ({
          agentId: member.agent_id,
          name: names.get(member.agent_id)?.name ?? member.vertical ?? member.agent_id,
          role: member.role,
          runtime: names.get(member.agent_id)?.runtime,
        })),
      }));
    } catch {
      // No team yet, or no control plane: the menu offers the setup screen, which explains which one.
      setTeams((current) => ({ ...current, [id]: null }));
    }
  }, []);

  useEffect(() => {
    if (projectId) void loadTeam(projectId);
  }, [projectId, loadTeam]);

  if (!project || !projectId) return null;

  const team = teams[projectId];
  const agent = defaultMember(team, selectedAgents[projectId]);
  const actions: ContextActions = {
    selectProject: onSelectProject,
    selectAgent: (id, agentId) => {
      setSelectedAgents((current) => ({ ...current, [id]: agentId }));
      if (id !== projectId) onSelectProject(id);
    },
    open: onOpenTarget,
  };

  const toggle = (crumb: Crumb, anchor: HTMLElement): void => {
    if (open?.crumb === crumb) {
      setOpen(null);
      return;
    }
    setOpen({ crumb, anchor });
    // Rosters change on other screens, so every opening asks again.
    for (const candidate of crumb === 'project' ? projects : [project]) void loadTeam(candidate.id);
  };

  const crumbs: Array<{ id: Crumb; kind: string; value: string; dot: string }> = [
    { id: 'project', kind: 'Project', value: project.name, dot: 'project' },
    { id: 'team', kind: 'Team', value: team === undefined ? '…' : team?.length ? `${team.length} agents` : 'Not set up', dot: 'team' },
    { id: 'agent', kind: 'Agent', value: agent?.name ?? (team === undefined ? '…' : 'None'), dot: 'agent' },
  ];

  return (
    <nav className="kp-context" aria-label="Project, team and agent">
      {crumbs.filter((crumb) => agentPicker || crumb.id === 'project').map((crumb) => (
        <button
          key={crumb.id}
          type="button"
          className={`kp-context-crumb is-${crumb.id}`}
          aria-haspopup="menu"
          aria-expanded={open?.crumb === crumb.id}
          title={`${crumb.kind}: ${crumb.value}`}
          onClick={(event) => toggle(crumb.id, event.currentTarget)}
        >
          {crumb.id === 'agent' && agent ? (
            <AgentFace id={agent.agentId} name={agent.name} size={18} paused />
          ) : (
            <span className={`kp-cascade-dot is-${crumb.dot}`} style={crumb.id === 'project' ? { background: projectColor(projects, project.id) } : undefined} aria-hidden="true" />
          )}
          <span className="kp-context-kind">{crumb.kind}</span>
          <span className="kp-context-value">{crumb.value}</span>
          <ChevronDown size={12} aria-hidden="true" />
        </button>
      ))}
      {open && (
        <CascadeMenu
          key={open.crumb}
          anchor={open.anchor}
          label={`${open.crumb} menu`}
          searchLabel={open.crumb === 'project' ? 'Search projects and agents' : undefined}
          nodes={
            open.crumb === 'project'
              ? projectMenu(projects, teams, projectId, actions)
              : open.crumb === 'team'
                ? teamMenu(projectId, teams, actions)
                : agentMenu(projectId, teams, agent?.agentId, actions)
          }
          onClose={() => setOpen(null)}
        />
      )}
    </nav>
  );
}
