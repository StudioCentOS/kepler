import { DeleteItem } from './ConversationMenu';
import { useEffect, useMemo, useState, type ReactElement } from 'react';
import { isLeftNavActive } from '../leftNavActive';
import { splitProjectGroups } from '../projectGroupSplit';
import {
  Archive,
  ArrowLeft,
  ArrowRight,
  Bot,
  Brain,
  Check,
  Clock,
  ChevronDown,
  ChevronRight,
  Folder,
  FolderOpen,
  Inbox,
  GitFork,
  LayoutGrid,
  ListChecks,
  ListFilter,
  MessageSquare,
  MoreVertical,
  PanelLeftClose,
  PanelLeftOpen,
  Pencil,
  Pin,
  Plus,
  Search,
  Settings,
  Terminal,
  Trash2,
  X,
  Columns3,
  Users,
} from 'lucide-react';
import type {
  Agent,
  AgentRun,
  EngineeringVertical,
  HerdrCliProfile,
  HerdrSession,
  Project,
  Repository,
  Task,
  UserPublic,
} from '../../../../shared/commandCenter';
import { KeplerMarkSmall } from '../KeplerBrand';
import {
  formatRelativeTime,
  projectChatTarget,
  type WorkspaceGroup,
  type WorkspaceMissionItem,
} from '../agentManagerHelpers';
import type { AutCirThemeDefinition } from '../themes';
import type { LeftNavGroupKey } from '../workspaceLayout';
import type { AgentStudioMode } from './AgentVerticalizerModal';
import type { SettingsHubTab } from '../views/SettingsHubView';
import { conversationMenuAnchor, fixedMenuStyle, type MenuAnchor } from '../menuAnchor';
import type { AgentPlacesView } from '../apiClient';
import { AgentPlaces, placesLabel } from './AgentPlaces';
import { AttentionGlyph } from './AttentionBadge';
import { attentionLabel, projectState, type AgentRow } from '../agentStatus';
import { projectColor } from '../projectColor';
import { isLead } from '../liveTurns';
import type { PluginPage } from '../ownPlugins';

export interface KeplerLeftSidebarProps {
  open: boolean;
  width: number;
  activeView: string;
  centerMode: string;
  settingsTab?: string;
  /** True while the Agents hub (studio, roster, runs, CLIs) is open inside Plugins. */
  orchestratorOpen?: boolean;
  inboxOpen?: boolean;
  organizationName: string;
  currentUser: UserPublic;
  userInitials: string;
  activeTheme: AutCirThemeDefinition;
  projects: Project[];
  repositories: Repository[];
  focusedProjectId: string | null;
  primaryRepo: Repository | null;
  branchName: string;
  collapsedGroups: Record<LeftNavGroupKey, boolean>;
  sidebarFilter: string;
  workspaceGroups: WorkspaceGroup[];
  filteredVerticals: EngineeringVertical[];
  verticalCliBindings: Record<string, string>;
  herdrCatalog: HerdrCliProfile[];
  herdrSessions: HerdrSession[];
  agents: Agent[];
  tasks: Task[];
  runs: AgentRun[];
  skillsCount: number;
  agentRows: AgentRow[];
  agentPlaces: AgentPlacesView | null;
  attentionCount: number;
  /** The pages of Kepler's own plugins that are on. */
  pages: readonly PluginPage[];
  selectedVerticalId: string;
  activeWorkflowId?: string | null;
  activePlanId?: string | null;
  activeStreamSessionId?: string | null;
  selectedSessionId?: string | null;
  busy: boolean;
  canGovern: boolean;
  canManage: boolean;
  canGoBack?: boolean;
  canGoForward?: boolean;
  onGoBack?: () => void;
  onGoForward?: () => void;
  onCollapse: () => void;
  onExpand?: () => void;
  onSelectProject: (projectId: string | null) => void;
  onToggleGroup: (group: LeftNavGroupKey) => void;
  onSidebarFilterChange: (value: string) => void;
  onNavigateView: (view: string, tab?: string) => void;
  onSetCenterMode: (mode: 'agent_thread' | 'workflows' | 'automations' | 'plugins' | 'board') => void;
  onStartNewMission: (projectId?: string, repositoryId?: string) => void;
  onOpenMission: (kind: 'workflow' | 'plan' | 'chat', id: string) => void;
  onFocusSession: (session: HerdrSession) => void;
  onOpenProjectSpace: (projectId: string) => void;
  onOpenProjectTasks?: (projectId: string) => void;
  onOpenLead?: (projectId: string) => void;
  onEditTeam?: (projectId: string) => void;
  onRenameProject?: (projectId: string, name: string) => Promise<void>;
  onArchiveProject?: (projectId: string, archived: boolean) => Promise<void>;
  onDeleteProject?: (projectId: string) => Promise<void>;
  onSelectVertical: (verticalId: string) => void;
  onBindVerticalCli: (verticalId: string, cliId: string) => void;
  onQuickLaunchVertical: (vertical: EngineeringVertical) => void;
  onQuickLaunchAgent?: (agent: Agent) => void;
  onSpawnSquad?: () => void;
  onOpenAgentStudio: (mode: AgentStudioMode) => void;
  onOpenWorkspaceOnboarding?: () => void;
  pinnedSessionIds?: Set<string>;
  onRenameConversation?: (sessionId: string, newTitle: string) => Promise<void>;
  onPinConversation?: (sessionId: string, pinned: boolean) => Promise<void>;
  onForkConversation?: (sessionId: string, title: string) => Promise<void>;
  onDeleteConversation?: (sessionId: string) => Promise<void>;
  onLogout?: () => void;
}

/** Chats a project shows before "Show all". */
const CHATS_SHOWN = 3;

/** The goal of a worker without the marks of code. */
function plainWork(label: string): string {
  return label.replaceAll('`', '');
}

export function KeplerLeftSidebar({
  open,
  width,
  activeView,
  centerMode,
  orchestratorOpen = false,
  inboxOpen = false,
  organizationName,
  focusedProjectId,
  collapsedGroups,
  sidebarFilter,
  workspaceGroups,
  herdrSessions,
  attentionCount,
  pages,
  activeWorkflowId,
  activePlanId,
  activeStreamSessionId,
  selectedSessionId,
  canGoBack = false,
  canGoForward = false,
  onGoBack,
  onGoForward,
  onCollapse,
  onExpand,
  onSelectProject,
  onToggleGroup,
  onSidebarFilterChange,
  onNavigateView,
  onSetCenterMode,
  onStartNewMission,
  onOpenMission,
  onFocusSession,
  onOpenProjectSpace,
  onOpenProjectTasks,
  onOpenLead,
  onEditTeam,
  onRenameProject,
  onArchiveProject,
  onDeleteProject,
  onOpenWorkspaceOnboarding,
  pinnedSessionIds,
  onRenameConversation,
  onPinConversation,
  onForkConversation,
  onDeleteConversation,
  projects,
  runs,
  tasks,
  filteredVerticals,
  agentRows,
  agentPlaces,
}: KeplerLeftSidebarProps): ReactElement {
  const [collapsedWorkspaces, setCollapsedWorkspaces] = useState<Record<string, boolean>>({});
  const [showSearch, setShowSearch] = useState(false);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState('');
  const [renamingProjectId, setRenamingProjectId] = useState<string | null>(null);
  const [projectRenameDraft, setProjectRenameDraft] = useState('');
  const [openMenuId, setOpenMenuId] = useState<string | null>(null);
  const [allChats, setAllChats] = useState<Record<string, boolean>>({});
  const [menuAnchor, setMenuAnchor] = useState<MenuAnchor | null>(null);


  // Deduplicated pinned conversations
  const pinnedItems = useMemo(() => {
    if (!pinnedSessionIds || pinnedSessionIds.size === 0) return [];
    const seen = new Set<string>();
    const list: WorkspaceMissionItem[] = [];
    for (const g of workspaceGroups) {
      for (const m of g.missions) {
        if (m.kind === 'chat' && pinnedSessionIds.has(m.id) && !seen.has(m.id)) {
          seen.add(m.id);
          list.push(m);
        }
      }
    }
    return list;
  }, [workspaceGroups, pinnedSessionIds]);

  // Flat chronologically sorted conversations (like Antigravity's clean Conversations list)
  const flatConversations = useMemo(() => {
    const seen = new Set<string>();
    const list: WorkspaceMissionItem[] = [];
    for (const g of workspaceGroups) {
      // The chats of a project are under it.
      if (g.projectId) continue;
      for (const m of g.missions) {
        if (m.kind === 'chat' && pinnedSessionIds?.has(m.id)) continue;
        const key = `${m.kind}:${m.id}`;
        if (seen.has(key)) continue;
        seen.add(key);
        list.push(m);
      }
    }
    return list.sort((a, b) => Date.parse(b.timestamp || '0') - Date.parse(a.timestamp || '0'));
  }, [workspaceGroups, pinnedSessionIds]);


  const projectGroups = useMemo(
    () =>
      workspaceGroups
        .filter((group) => group.projectId || group.repositoryId)
        .sort((x, y) => x.name.localeCompare(y.name)),
    [workspaceGroups],
  );
  const archivedProjectIds = useMemo(
    () => new Set(projects.filter((project) => project.status === 'archived').map((project) => project.id)),
    [projects],
  );
  const { active: activeProjectGroups, archived: archivedProjectGroups } = splitProjectGroups(
    projectGroups,
    archivedProjectIds,
    focusedProjectId,
  );

  const isNavActive = (id: string): boolean => isLeftNavActive(id, { activeView, centerMode, orchestratorOpen, inboxOpen });

  useEffect(() => {
    if (!openMenuId) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        setOpenMenuId(null);
      }
    };
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null;
      if (!target?.closest('.kp-conv-popover') && !target?.closest('.kp-conv-menu-btn')) {
        setOpenMenuId(null);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('mousedown', onPointerDown);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('mousedown', onPointerDown);
    };
  }, [openMenuId]);

  function openSettings(tab?: SettingsHubTab): void {
    onNavigateView('settings', tab);
  }

  function renderConversationRow(item: WorkspaceMissionItem, prefix = 'conv'): ReactElement {
    const isCurrent =
      (item.kind === 'workflow' && activeWorkflowId === item.id) ||
      (item.kind === 'plan' && activePlanId === item.id) ||
      (item.kind === 'chat' && activeStreamSessionId === item.id);
    const isPinned = item.kind === 'chat' && Boolean(pinnedSessionIds?.has(item.id));
    const isRenaming = item.kind === 'chat' && renamingId === item.id;
    const menuKey = `${prefix}-${item.id}`;
    const menuOpen = openMenuId === menuKey;

    if (isRenaming) {
      return (
        <form
          key={`${prefix}-${item.kind}-${item.id}`}
          className="kp-ag-conv-rename"
          onSubmit={async (e) => {
            e.preventDefault();
            const next = renameDraft.trim();
            if (next && onRenameConversation) {
              await onRenameConversation(item.id, next);
            }
            setRenamingId(null);
          }}
        >
          <input
            aria-label="Conversation title"
            className="cc-input"
            style={{ fontSize: 'var(--cc-fs-xs)', padding: '0 8px', flex: 1 }}
            value={renameDraft}
            onChange={(e) => setRenameDraft(e.target.value)}
            autoFocus
          />
          <button type="submit" className="kp-ag-head-icon" aria-label="Save title">
            <Check size={13} aria-hidden="true" />
          </button>
          <button
            type="button"
            className="kp-ag-head-icon"
            aria-label="Cancel rename"
            onClick={() => setRenamingId(null)}
          >
            <X size={13} aria-hidden="true" />
          </button>
        </form>
      );
    }

    return (
      <div
        key={`${prefix}-${item.kind}-${item.id}`}
        className={`kp-conv-row-wrap ${isCurrent ? 'active' : ''}${menuOpen ? ' menu-open' : ''}`}
      >
        <button
          type="button"
          className={`kp-ag-conv-row kp-conv-item ${isCurrent ? 'active' : ''}`}
          onClick={() => {
            setOpenMenuId(null);
            onOpenMission(item.kind, item.id);
          }}
          title={item.title}
        >
          {item.kind === 'chat' ? (
            <MessageSquare size={12} aria-hidden="true" style={{ flexShrink: 0, opacity: isCurrent ? 1 : 0.6 }} />
          ) : item.kind === 'workflow' ? (
            <Clock size={12} aria-hidden="true" style={{ flexShrink: 0, opacity: isCurrent ? 1 : 0.6 }} />
          ) : (
            <ListChecks size={12} aria-hidden="true" style={{ flexShrink: 0, opacity: isCurrent ? 1 : 0.6 }} />
          )}
          <span className="kp-ag-truncate">{item.title}</span>
          {item.title !== 'Lead' && projects.some((project) => isLead(item.id, project.id)) && <span className="kp-ag-lead">Lead</span>}
          <span className="kp-ag-conv-meta cc-num">{formatRelativeTime(item.timestamp).replace(' ago', '')}</span>
        </button>

        {item.kind === 'chat' && (
          <>
            <button
              type="button"
              className="kp-conv-menu-btn"
              aria-label={`Actions for ${item.title}`}
              aria-expanded={menuOpen}
              onClick={(e) => {
                const next = openMenuId === menuKey ? null : menuKey;
                setOpenMenuId(next);
                setMenuAnchor(next ? conversationMenuAnchor(e.currentTarget) : null);
              }}
            >
              <MoreVertical size={13} aria-hidden="true" />
            </button>
            {menuOpen && (
              <div
                className="kp-conv-popover"
                role="menu"
                data-placement={menuAnchor?.placement ?? 'below'}
                style={fixedMenuStyle(menuAnchor)}
              >
                {onPinConversation && (
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      setOpenMenuId(null);
                      void onPinConversation(item.id, !isPinned);
                    }}
                  >
                    <Pin size={13} aria-hidden="true" />
                    <span>{isPinned ? 'Unpin' : 'Pin'}</span>
                  </button>
                )}
                {onRenameConversation && (
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      setOpenMenuId(null);
                      setRenamingId(item.id);
                      setRenameDraft(item.title);
                    }}
                  >
                    <Pencil size={13} aria-hidden="true" />
                    <span>Rename</span>
                  </button>
                )}
                {onForkConversation && (
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      setOpenMenuId(null);
                      void onForkConversation(item.id, `${item.title} (Fork)`);
                    }}
                  >
                    <GitFork size={13} aria-hidden="true" />
                    <span>Fork</span>
                  </button>
                )}
                {onDeleteConversation && (
                  <DeleteItem
                    onDelete={() => {
                      setOpenMenuId(null);
                      void onDeleteConversation(item.id);
                    }}
                  />
                )}
              </div>
            )}
          </>
        )}
      </div>
    );
  }

  // Collapsed desktop icon rail (56px)
  if (!open) {
    return (
      <aside className="kp-left is-rail" aria-label="Primary navigation rail">
        <div className="kp-left-head">
          <button
            type="button"
            className="ag-icon-btn kp-touch-btn"
            onClick={() => (onExpand ? onExpand() : onCollapse())}
            aria-label="Expand sidebar"
            title="Expand sidebar (Ctrl+B)"
          >
            <PanelLeftOpen size={16} aria-hidden="true" />
          </button>
        </div>

        <nav className="kp-nav-primary" aria-label="Primary destinations">
          <button
            type="button"
            className="kp-nav-item"
            onClick={() => onStartNewMission(focusedProjectId ?? undefined)}
            aria-label="New chat"
            title="New chat"
          >
            <Plus size={16} aria-hidden="true" />
          </button>
          <button
            type="button"
            className={`kp-nav-item ${isNavActive('inbox') ? 'active' : ''}`}
            onClick={() => onNavigateView('inbox', 'queue')}
            aria-label={attentionCount > 0 ? `Inbox, ${attentionCount} waiting for you` : 'Inbox'}
            title="Inbox"
          >
            <Inbox size={16} aria-hidden="true" />
            {attentionCount > 0 && <span className="kp-nav-dot" aria-hidden="true" />}
          </button>
          <button
            type="button"
            className={`kp-nav-item ${isNavActive('agents') ? 'active' : ''}`}
            onClick={() => onNavigateView('agents', 'now')}
            aria-label="Agents"
            title="Agents: who is working and who waits for you"
          >
            <Bot size={16} aria-hidden="true" />
          </button>
          <button
            type="button"
            className={`kp-nav-item ${isNavActive('brain') ? 'active' : ''}`}
            onClick={() => onNavigateView('brain')}
            aria-label="Brain"
            title="Brain"
          >
            <Brain size={16} aria-hidden="true" />
          </button>
          <button
            type="button"
            className={`kp-nav-item ${isNavActive('automations') ? 'active' : ''}`}
            onClick={() => onSetCenterMode('automations')}
            aria-label="Automations"
            title="Automations"
          >
            <Clock size={16} aria-hidden="true" />
          </button>
          <button
            type="button"
            className={`kp-nav-item ${isNavActive('board') ? 'active' : ''}`}
            onClick={() => onSetCenterMode('board')}
            aria-label="Task board"
            title="Task board"
          >
            <Columns3 size={16} aria-hidden="true" />
          </button>
          <button
            type="button"
            className={`kp-nav-item ${isNavActive('plugins') ? 'active' : ''}`}
            onClick={() => onSetCenterMode('plugins')}
            aria-label="Market"
            title="Market"
          >
            <LayoutGrid size={16} aria-hidden="true" />
          </button>
          {pages.map(({ view, label, icon: Icon }) => (
            <button
              key={view}
              type="button"
              className={`kp-nav-item ${isNavActive(view) ? 'active' : ''}`}
              onClick={() => onNavigateView(view)}
              aria-label={label}
              title={label}
            >
              <Icon size={16} aria-hidden="true" />
            </button>
          ))}
        </nav>

        <div className="kp-left-footer" style={{ marginTop: 'auto' }}>
          {agentPlaces && agentPlaces.busy + agentPlaces.waiting.length > 0 && (
            <button
              type="button"
              className="kp-nav-item"
              onClick={() => (onExpand ? onExpand() : onCollapse())}
              aria-label={`Agents: ${placesLabel(agentPlaces)}`}
              title={`Agents: ${placesLabel(agentPlaces)}`}
            >
              <Users size={16} aria-hidden="true" />
              <span className="kp-nav-dot" aria-hidden="true" />
            </button>
          )}
          <button
            type="button"
            className={`kp-nav-item ${isNavActive('settings') ? 'active' : ''}`}
            onClick={() => openSettings()}
            aria-label="Settings"
            title="Settings"
          >
            <Settings size={16} aria-hidden="true" />
          </button>
        </div>
      </aside>
    );
  }

  /** Who works in the project now, then its latest chats. */
  const renderProjectWork = (group: WorkspaceGroup): ReactElement | null => {
    const working = (agentPlaces?.working ?? []).filter((item) => item.kind !== 'chat' && group.projectId && item.projectId === group.projectId);
    const chats = group.missions.filter((item) => item.kind === 'chat');
    const all = Boolean(allChats[group.id]);
    const shown = all ? chats : chats.slice(0, CHATS_SHOWN);
    if (working.length === 0 && chats.length === 0) return null;
    return (
      <div className="kp-ag-ws-work">
        {working.map((item) => (
          <button
            key={`${item.kind}-${item.reference ?? item.label}-${item.since}`}
            type="button"
            className="kp-ag-conv-row kp-ag-at-work"
            title={item.label}
            onClick={() => {
              const chat = projectChatTarget(group);
              if (chat) onOpenMission(chat.kind, chat.id);
            }}
          >
            <AttentionGlyph state="working" label="Working" />
            <span className="kp-ag-truncate">{plainWork(item.label)}</span>
            <span className="kp-ag-conv-meta">{item.kind === 'review' ? 'Review' : item.kind === 'worker' ? 'Worker' : 'Agent'}</span>
          </button>
        ))}
        {shown.map((item) => renderConversationRow(item, 'project'))}
        {chats.length > CHATS_SHOWN && (
          <button type="button" className="kp-ag-conv-row kp-ag-all-chats" onClick={() => setAllChats((prev) => ({ ...prev, [group.id]: !all }))}>
            {all ? 'Show less' : `Show all ${chats.length}`}
          </button>
        )}
      </div>
    );
  };

  const renderProjectGroup = (group: WorkspaceGroup) => {
    const groupKey = group.projectId || group.id;
    const menuKey = `project-${groupKey}`;
    const menuOpen = openMenuId === menuKey;
    const isCollapsed = Boolean(collapsedWorkspaces[groupKey]);
    const isFocused = Boolean(group.projectId && focusedProjectId === group.projectId);
    const project = group.projectId ? projects.find((item) => item.id === group.projectId) : undefined;
    const isRenaming = Boolean(group.projectId && renamingProjectId === group.projectId);
    const isArchived = project?.status === 'archived';
    // Every open project says where it stands, looked at or not.
    const state = projectState(agentRows, group.projectId ?? '') ?? 'idle';
    const toggleWs = () => setCollapsedWorkspaces((prev) => ({ ...prev, [groupKey]: !prev[groupKey] }));
    const commitRename = () => {
      const next = projectRenameDraft.trim();
      setRenamingProjectId(null);
      if (group.projectId && onRenameProject && next.length >= 2 && next !== group.name) {
        void onRenameProject(group.projectId, next);
      }
    };

    return (
      <div key={group.id} className={`kp-ag-ws-node${menuOpen ? ' menu-open' : ''}`}>
        <div className={`kp-ag-ws-row ${isFocused ? 'focused' : ''}`}>
          {isRenaming ? (
            <input
              className="kp-ag-ws-rename cc-input"
              autoFocus
              aria-label={`Rename ${group.name}`}
              value={projectRenameDraft}
              onChange={(e) => setProjectRenameDraft(e.target.value)}
              onBlur={commitRename}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  commitRename();
                } else if (e.key === 'Escape') {
                  e.preventDefault();
                  setRenamingProjectId(null);
                }
              }}
            />
          ) : (
            <button
              type="button"
              className="kp-ag-ws-trigger"
              onClick={() => {
                if (!group.projectId) return;
                // Pressing a project opens its chat: the latest one, or a new conversation.
                onSelectProject(group.projectId);
                const chat = projectChatTarget(group);
                if (chat) onOpenMission(chat.kind, chat.id);
                else onStartNewMission(group.projectId, group.repositoryId);
              }}
              title={`Open the chat of ${group.name}`}
            >
              {isCollapsed ? (
                <Folder size={13} aria-hidden="true" style={{ color: projectColor(projects, group.projectId) }} />
              ) : (
                <FolderOpen size={13} aria-hidden="true" style={{ color: projectColor(projects, group.projectId) }} />
              )}
              <span className="kp-ag-truncate">{group.name}</span>
              {group.projectId && !isArchived && <AttentionGlyph state={state} label={attentionLabel(state)} />}
            </button>
          )}
          <div className="kp-ag-ws-actions">
            {group.projectId && (
              <button
                type="button"
                className="kp-ag-ws-plus kp-conv-menu-btn kp-project-menu-btn"
                title={`Project actions for ${group.name}`}
                aria-label={`Project actions for ${group.name}`}
                aria-expanded={menuOpen}
                onClick={(e) => {
                  const next = menuOpen ? null : menuKey;
                  setOpenMenuId(next);
                  setMenuAnchor(next ? conversationMenuAnchor(e.currentTarget) : null);
                }}
              >
                <MoreVertical size={14} aria-hidden="true" />
              </button>
            )}
            <button
              type="button"
              className="kp-ag-ws-plus"
              title={isCollapsed ? `Show the chats of ${group.name}` : `Hide the chats of ${group.name}`}
              aria-label={isCollapsed ? `Show the chats of ${group.name}` : `Hide the chats of ${group.name}`}
              aria-expanded={!isCollapsed}
              onClick={toggleWs}
            >
              {isCollapsed ? <ChevronRight size={12} aria-hidden="true" /> : <ChevronDown size={12} aria-hidden="true" />}
            </button>
            <button
              type="button"
              className="kp-ag-ws-plus"
              title={`New conversation in ${group.name}`}
              aria-label={`New conversation in ${group.name}`}
              onClick={() => onStartNewMission(group.projectId, group.repositoryId)}
            >
              <Plus size={13} aria-hidden="true" />
            </button>
          </div>
        </div>
        {!isCollapsed && !isArchived && renderProjectWork(group)}
        {menuOpen && group.projectId && (
          <div
            className="kp-conv-popover kp-project-popover"
            role="menu"
            data-placement={menuAnchor?.placement ?? 'below'}
            style={fixedMenuStyle(menuAnchor, 200)}
          >
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                setOpenMenuId(null);
                onOpenProjectSpace(group.projectId!);
              }}
            >
              <FolderOpen size={13} aria-hidden="true" />
              <span>Project settings</span>
            </button>
            {onEditTeam && !isArchived && (
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setOpenMenuId(null);
                  onEditTeam(group.projectId!);
                }}
              >
                <Users size={13} aria-hidden="true" />
                <span>Edit team</span>
              </button>
            )}
            {onOpenLead && !isArchived && (
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setOpenMenuId(null);
                  onOpenLead(group.projectId!);
                }}
              >
                <Bot size={13} aria-hidden="true" />
                <span>Talk to the lead</span>
              </button>
            )}
            {onOpenProjectTasks && (
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setOpenMenuId(null);
                  onOpenProjectTasks(group.projectId!);
                }}
              >
                <ListChecks size={13} aria-hidden="true" />
                <span>Open task board</span>
              </button>
            )}
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                setOpenMenuId(null);
                onStartNewMission(group.projectId!, group.repositoryId);
              }}
            >
              <MessageSquare size={13} aria-hidden="true" />
              <span>New conversation</span>
            </button>
            {onRenameProject && (
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setOpenMenuId(null);
                  setRenamingProjectId(group.projectId!);
                  setProjectRenameDraft(group.name);
                }}
              >
                <Pencil size={13} aria-hidden="true" />
                <span>Rename</span>
              </button>
            )}
            {onArchiveProject && (
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setOpenMenuId(null);
                  void onArchiveProject(group.projectId!, !isArchived);
                }}
              >
                <Archive size={13} aria-hidden="true" />
                <span>{isArchived ? 'Restore' : 'Archive'}</span>
              </button>
            )}
            {onDeleteProject && (
              <button
                type="button"
                role="menuitem"
                className="danger"
                onClick={() => {
                  setOpenMenuId(null);
                  void onDeleteProject(group.projectId!);
                }}
              >
                <Trash2 size={13} aria-hidden="true" />
                <span>Delete project</span>
              </button>
            )}
          </div>
        )}
      </div>
    );
  };

  return (
    <aside
      className="kp-left kp-ag-left open"
      style={{ width }}
      aria-label="Primary navigation"
    >
      {/* 1. Antigravity Header Toolbar: Mark + Collapse + Back / Forward + Filter Search */}
      <div className="kp-left-head kp-ag-left-head">
        <div className="kp-ag-left-toolbar">
          <button
            type="button"
            className="kp-ag-logo-btn"
            onClick={() => onNavigateView('brain')}
            title={`Kepler · ${organizationName} · Central Brain`}
            aria-label="Kepler Central Brain"
          >
            <KeplerMarkSmall size={21} />
          </button>

          <button
            type="button"
            className="ag-icon-btn kp-ag-tool-icon"
            onClick={onCollapse}
            aria-label="Collapse sidebar"
            title="Collapse sidebar (Ctrl+B)"
          >
            <PanelLeftClose size={15} aria-hidden="true" />
          </button>

          <button
            type="button"
            className="ag-icon-btn kp-ag-tool-icon"
            disabled={!canGoBack}
            onClick={() => onGoBack?.()}
            aria-label="Navigate back"
            title="Back"
          >
            <ArrowLeft size={14} aria-hidden="true" />
          </button>

          <button
            type="button"
            className="ag-icon-btn kp-ag-tool-icon"
            disabled={!canGoForward}
            onClick={() => onGoForward?.()}
            aria-label="Navigate forward"
            title="Forward"
          >
            <ArrowRight size={14} aria-hidden="true" />
          </button>

          <button
            type="button"
            className={`ag-icon-btn kp-ag-tool-icon ${showSearch ? 'active' : ''}`}
            onClick={() => setShowSearch((v) => !v)}
            aria-label="Filter conversations"
            aria-pressed={showSearch}
            title="Filter conversations & projects"
          >
            <Search size={14} aria-hidden="true" />
          </button>
        </div>
      </div>

      {/* 2. Calm Antigravity Navigation */}
      <div className="kp-ag-left-scroll">
        {showSearch && (
          <div className="kp-ag-filter-wrap">
            <input
              aria-label="Filter conversations and workspaces"
              className="ag-search cc-input"
              placeholder="Filter conversations..."
              value={sidebarFilter}
              onChange={(e) => onSidebarFilterChange(e.target.value)}
              autoFocus
            />
          </div>
        )}

        {/* Two things at the top: start talking, and see what waits for you. Everything else is below. */}
        <nav className="kp-nav-primary kp-ag-nav-clean" aria-label="Primary navigation">
          <button
            type="button"
            className="kp-ag-nav-row kp-ag-nav-new"
            onClick={() => onStartNewMission(focusedProjectId ?? undefined)}
            title="New chat"
          >
            <span className="kp-ag-nav-row-left">
              <Plus size={15} aria-hidden="true" />
              <span className="kp-ag-nav-row-label">New chat</span>
            </span>
          </button>
          <button
            type="button"
            className={`kp-ag-nav-row ${isNavActive('inbox') ? 'active' : ''}`}
            onClick={() => onNavigateView('inbox', 'queue')}
            title="Inbox: what is waiting for you"
          >
            <span className="kp-ag-nav-row-left">
              <Inbox size={15} aria-hidden="true" />
              <span className="kp-ag-nav-row-label">Inbox</span>
            </span>
            {attentionCount > 0 && (
              <span className="kp-ag-sidebar-meta kp-ag-inbox-count cc-num" aria-label={`${attentionCount} waiting for you`}>
                {attentionCount}
              </span>
            )}
          </button>
          <button
            type="button"
            className={`kp-ag-nav-row ${isNavActive('agents') ? 'active' : ''}`}
            onClick={() => onNavigateView('agents', 'now')}
            title="Agents: who is working and who waits for you"
          >
            <span className="kp-ag-nav-row-left">
              <Bot size={15} aria-hidden="true" />
              <span className="kp-ag-nav-row-label">Agents</span>
            </span>
          </button>
        </nav>

        {/* Pinned Conversations (Clean typography, short relative time, zero status dots) */}
        {pinnedItems.length > 0 && (
          <section className="kp-ag-section" aria-label="Pinned conversations">
            <div className="kp-ag-section-head">
              <span className="kp-ag-section-label">Pinned</span>
              <button
                type="button"
                className={`kp-ag-head-icon ${showSearch ? 'active' : ''}`}
                title="Filter pinned & recent conversations"
                aria-label="Filter conversations"
                aria-pressed={showSearch}
                onClick={() => setShowSearch((v) => !v)}
              >
                <ListFilter size={13} aria-hidden="true" />
              </button>
            </div>
            <div className="kp-ag-tree">
              {pinnedItems.map((item) => renderConversationRow(item, 'pin'))}
            </div>
          </section>
        )}

        {/* Collapsible Projects Tree */}
        <section className="kp-ag-section" aria-label="Projects">
          <div className="kp-ag-section-head">
            <button
              type="button"
              className="kp-ag-section-toggle"
              aria-expanded={!collapsedGroups.workspace}
              onClick={() => onToggleGroup('workspace')}
            >
              <span>Projects</span>
              {collapsedGroups.workspace ? (
                <ChevronRight size={12} aria-hidden="true" />
              ) : (
                <ChevronDown size={12} aria-hidden="true" />
              )}
            </button>
            <button
              type="button"
              className="kp-ag-head-icon"
              title="Add, attach, or clone repository project"
              aria-label="Add project"
              onClick={() => (onOpenWorkspaceOnboarding ? onOpenWorkspaceOnboarding() : onNavigateView('projects'))}
            >
              <Plus size={14} aria-hidden="true" />
            </button>
          </div>

          {!collapsedGroups.workspace && (
            <div className="kp-ag-tree">
              {activeProjectGroups.length === 0 && archivedProjectGroups.length === 0 ? (
                // The + above already adds a project; this row is only for a workspace with none.
                <button
                  type="button"
                  className="kp-ag-nav-row"
                  onClick={() => (onOpenWorkspaceOnboarding ? onOpenWorkspaceOnboarding() : onNavigateView('projects'))}
                >
                  <span className="kp-ag-nav-row-left">
                    <Plus size={14} aria-hidden="true" />
                    <span className="kp-ag-nav-row-label">Add project workspace</span>
                  </span>
                </button>
              ) : (
                activeProjectGroups.map(renderProjectGroup)
              )}
              {archivedProjectGroups.length > 0 && (
                // With no active project the archived ones are the only projects there are: show them.
                <details
                  key={activeProjectGroups.length === 0 ? 'only-archived' : 'some-active'}
                  className="kp-past-chats kp-ag-archive-projects"
                  open={activeProjectGroups.length === 0}
                >
                  <summary>{activeProjectGroups.length === 0 ? 'Archived' : 'Archived and linked'} ({archivedProjectGroups.length})</summary>
                  <div className="kp-ag-tree">{archivedProjectGroups.map(renderProjectGroup)}</div>
                </details>
              )}
            </div>
          )}
        </section>

        {flatConversations.length > 0 && (
          <details className="kp-past-chats">
            <summary>Chats without a project ({flatConversations.length})</summary>
            <div className="kp-ag-tree">{flatConversations.slice(0, 30).map((item) => renderConversationRow(item, 'list'))}</div>
          </details>
        )}

      </div>

      {/* Bottom: the places you go now and then, then Settings. */}
      <div className="kp-ag-bottom-stack kp-ag-single-footer">
        {/* Nobody at work and nobody in line: the row would say nothing. */}
        {agentPlaces && agentPlaces.busy + agentPlaces.waiting.length > 0 && <AgentPlaces places={agentPlaces} projectNames={Object.fromEntries(projects.map((project) => [project.id, project.name]))} />}
        <button
          type="button"
          className={`kp-ag-nav-row ${isNavActive('brain') ? 'active' : ''}`}
          onClick={() => onNavigateView('brain')}
          title="Brain: notes of projects, teams and agents"
        >
          <span className="kp-ag-nav-row-left">
            <Brain size={15} aria-hidden="true" />
            <span className="kp-ag-nav-row-label">Brain</span>
          </span>
        </button>
        <button
          type="button"
          className={`kp-ag-nav-row ${isNavActive('automations') ? 'active' : ''}`}
          onClick={() => onSetCenterMode('automations')}
          title="Automations: work that starts on its own"
        >
          <span className="kp-ag-nav-row-left">
            <Clock size={15} aria-hidden="true" />
            <span className="kp-ag-nav-row-label">Automations</span>
          </span>
        </button>
        <button
          type="button"
          className={`kp-ag-nav-row ${isNavActive('board') ? 'active' : ''}`}
          onClick={() => onSetCenterMode('board')}
          title="Task board: kanban cards for every project and team"
        >
          <span className="kp-ag-nav-row-left">
            <Columns3 size={15} aria-hidden="true" />
            <span className="kp-ag-nav-row-label">Task board</span>
          </span>
        </button>
        <button
          type="button"
          className={`kp-ag-nav-row ${isNavActive('plugins') ? 'active' : ''}`}
          onClick={() => onSetCenterMode('plugins')}
          title="Market: agents, plugins, runs and teams"
        >
          <span className="kp-ag-nav-row-left">
            <LayoutGrid size={15} aria-hidden="true" />
            <span className="kp-ag-nav-row-label">Market</span>
          </span>
        </button>
        {pages.map(({ view, label, title, icon: Icon }) => (
          <button
            key={view}
            type="button"
            className={`kp-ag-nav-row ${isNavActive(view) ? 'active' : ''}`}
            onClick={() => onNavigateView(view)}
            title={title}
          >
            <span className="kp-ag-nav-row-left">
              <Icon size={15} aria-hidden="true" />
              <span className="kp-ag-nav-row-label">{label}</span>
            </span>
          </button>
        ))}
        <button
          type="button"
          className={`kp-ag-nav-row ${isNavActive('settings') ? 'active' : ''}`}
          onClick={() => openSettings()}
        >
          <span className="kp-ag-nav-row-left">
            <Settings size={15} aria-hidden="true" />
            <span className="kp-ag-nav-row-label">Settings</span>
          </span>
        </button>
      </div>
    </aside>
  );
}
