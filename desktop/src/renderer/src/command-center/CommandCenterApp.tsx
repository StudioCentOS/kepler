import { WORKSPACE_AUTO_UPDATE_KEY } from '../../../shared/workspaceTools';
import { useCallback, useEffect, useRef, useState, type ReactElement } from 'react';
import {
  Bot,
  Brain,
  Cloud,
  FolderKanban,
  MessageSquare,
  Network,
  Puzzle,
  Settings,
  Workflow,
} from 'lucide-react';
import type {
  Agent,
  AgentRun,
  Approval,
  AuditEvent,
  AuthStatus,
  BrainSession,
  BudgetLimit,
  CloudTab,
  EngineeringVertical,
  GovernancePolicy,
  Incident,
  IntegrationPublic,
  KnowledgeDocument,
  MemoryEntry,
  ModelRoute,
  OrchestrationPlan,
  Organization,
  Project,
  Repository,
  Task,
  TeamNotification,
  UserPublic,
} from '../../../shared/commandCenter';
import './commandCenter.css';
import './keplerIde.css';
import './calm.css';
import { ApiError, api, loadInitialWorkspaceSession, setSessionToken } from './apiClient';
import { KeplerMark } from './KeplerBrand';
import { AuthGate } from './AuthGate';
import { CommandPalette, type PaletteQuickAction } from './components/CommandPalette';
import type { AgentsHubTab } from './views/AgentsHubView';
import { BrainView } from './views/BrainView';
import { BrainVault, type BrainFocus } from './views/BrainVault';
import type { ContextTarget } from './contextMenu';
import type { TaskFilter } from './taskTree';
import type { AutomationsTab } from './views/AutomationsView';
import type { CustomizationsSubView } from './views/CustomizationsView';
import type { InboxHubTab } from './views/InboxHubView';
import { MissionControlView } from './views/MissionControlView';
import { ProjectsHubView, type ProjectsHubTab } from './views/ProjectsHubView';
import type { SettingsHubTab } from './views/SettingsHubView';
import { CloudView } from './views/CloudView';
import {
  THEME_STORAGE_KEY,
  getThemeById,
  DEFAULT_WORKSPACE_THEME,
  resolveThemeId,
  type AutCirThemeId,
} from './themes';
import { useDocumentTheme } from './documentTheme';

export type NavView =
  | 'brain'
  | 'orchestrator'
  | 'agents'
  | 'mission_control'
  | 'automations'
  | 'swarm'
  | 'plugins'
  | 'projects'
  | 'workflows'
  | 'settings'
  | 'cloud';

interface NavHistoryEntry {
  view: NavView;
  automationsTab: AutomationsTab;
  customSubView: CustomizationsSubView;
  agentsTab: AgentsHubTab;
  projectsTab: ProjectsHubTab;
  settingsTab: SettingsHubTab;
  cloudTab: CloudTab;
}

const NAV_ITEMS: Array<{ id: NavView; label: string; group: string; icon: typeof Workflow }> = [
  { id: 'brain', label: 'Brain', group: 'Workspace', icon: Brain },
  { id: 'orchestrator', label: 'Orchestrator', group: 'Workspace', icon: Network },
  { id: 'agents', label: 'Agents', group: 'Workspace', icon: Bot },
  { id: 'mission_control', label: 'Conversations', group: 'Threads', icon: MessageSquare },
  { id: 'projects', label: 'Projects', group: 'Engineering', icon: FolderKanban },
  { id: 'cloud', label: 'Cloud', group: 'System', icon: Cloud },
  { id: 'automations', label: 'Automations', group: 'System', icon: Workflow },
  { id: 'plugins', label: 'Plugins', group: 'System', icon: Puzzle },
  { id: 'settings', label: 'Settings', group: 'System', icon: Settings },
];

function isStudioView(
  view: NavView,
): view is
  | 'agents'
  | 'mission_control'
  | 'automations'
  | 'swarm'
  | 'plugins'
  | 'workflows'
  | 'settings' {
  return (
    view === 'agents' ||
    view === 'mission_control' ||
    view === 'automations' ||
    view === 'swarm' ||
    view === 'plugins' ||
    view === 'workflows' ||
    view === 'settings'
  );
}

export function CommandCenterApp(): ReactElement {
  const [themeId, setThemeId] = useState<AutCirThemeId>(() => {
    try {
      const savedTheme = window.localStorage.getItem(THEME_STORAGE_KEY);
      return savedTheme ? resolveThemeId(savedTheme) : DEFAULT_WORKSPACE_THEME;
    } catch {
      return DEFAULT_WORKSPACE_THEME;
    }
  });
  useDocumentTheme(themeId, getThemeById(themeId).mode);
  const desktop = Boolean(window.kepler?.requestCommandCenter);
  const [authStatus, setAuthStatus] = useState<AuthStatus | null>(null);
  const [authError, setAuthError] = useState<string | null>(null);
  const [user, setUser] = useState<UserPublic | null>(null);
  const [org, setOrg] = useState<Organization | null>(null);

  const [activeView, updateActiveView] = useState<NavView>('mission_control');
  const [automationsTab, setAutomationsTab] = useState<AutomationsTab>('routines');
  const [inboxTab, setInboxTab] = useState<InboxHubTab>('queue');
  const [customSubView, setCustomSubView] = useState<CustomizationsSubView>('main');
  const [projectsTab, setProjectsTab] = useState<ProjectsHubTab>('projects');
  const [agentsTab, setAgentsTab] = useState<AgentsHubTab>('team');
  const [settingsTab, setSettingsTab] = useState<SettingsHubTab>('appearance');
  const [cloudTab, setCloudTab] = useState<CloudTab>('overview');
  const [focusedProjectId, setFocusedProjectId] = useState<string>();
  const [brainTab, setBrainTab] = useState<'notes' | 'plans'>('notes');
  const [brainFocus, setBrainFocus] = useState<BrainFocus>();
  const [taskFilter, setTaskFilter] = useState<TaskFilter>();
  const [workflowBrief, setWorkflowBrief] = useState<{ projectId: string; text: string }>();
  const [navigationRevision, setNavigationRevision] = useState(0);

  const initialEntry: NavHistoryEntry = {
    view: 'mission_control',
    automationsTab: 'routines',
    customSubView: 'main',
    agentsTab: 'team',
    projectsTab: 'projects',
    settingsTab: 'appearance',
    cloudTab: 'overview',
  };
  const [historyState, setHistoryState] = useState<{ stack: NavHistoryEntry[]; index: number }>({
    stack: [initialEntry],
    index: 0,
  });

  const navStateRef = useRef<NavHistoryEntry>(initialEntry);
  navStateRef.current = {
    view: activeView,
    automationsTab,
    customSubView,
    agentsTab,
    projectsTab,
    settingsTab,
    cloudTab,
  };

  const applyNavEntry = useCallback((entry: NavHistoryEntry, pushHistory = true) => {
    if (entry.view !== 'workflows' && entry.view !== 'automations') {
      setWorkflowBrief(undefined);
    }
    // Two changes made by one click must build on each other, not on the last render.
    navStateRef.current = entry;
    updateActiveView(entry.view);
    setAutomationsTab(entry.automationsTab);
    setCustomSubView(entry.customSubView);
    setAgentsTab(entry.agentsTab);
    setProjectsTab(entry.projectsTab);
    setSettingsTab(entry.settingsTab);
    setCloudTab(entry.cloudTab);
    setNavigationRevision((revision) => revision + 1);

    if (pushHistory) {
      setHistoryState((prev) => {
        const current = prev.stack[prev.index];
        if (
          current &&
          current.view === entry.view &&
          current.automationsTab === entry.automationsTab &&
          current.customSubView === entry.customSubView &&
          current.agentsTab === entry.agentsTab &&
          current.projectsTab === entry.projectsTab &&
          current.settingsTab === entry.settingsTab &&
          current.cloudTab === entry.cloudTab
        ) {
          return prev;
        }
        const trimmed = prev.stack.slice(0, prev.index + 1);
        const nextStack = [...trimmed, entry].slice(-40);
        return { stack: nextStack, index: nextStack.length - 1 };
      });
    }
  }, []);

  const canGoBack = historyState.index > 0;
  const canGoForward = historyState.index < historyState.stack.length - 1;

  const handleGoBack = useCallback(() => {
    setHistoryState((prev) => {
      if (prev.index <= 0) return prev;
      const nextIndex = prev.index - 1;
      const target = prev.stack[nextIndex];
      queueMicrotask(() => applyNavEntry(target, false));
      return { ...prev, index: nextIndex };
    });
  }, [applyNavEntry]);

  const handleGoForward = useCallback(() => {
    setHistoryState((prev) => {
      if (prev.index >= prev.stack.length - 1) return prev;
      const nextIndex = prev.index + 1;
      const target = prev.stack[nextIndex];
      queueMicrotask(() => applyNavEntry(target, false));
      return { ...prev, index: nextIndex };
    });
  }, [applyNavEntry]);

  const setActiveView = useCallback(
    (next: NavView) => {
      applyNavEntry({ ...navStateRef.current, view: next }, true);
    },
    [applyNavEntry],
  );

  const navigateTo = useCallback(
    (target: string, explicitTab?: string) => {
      const cur = navStateRef.current;
      switch (target) {
        case 'brain':
          applyNavEntry({ ...cur, view: 'brain' }, true);
          return;
        case 'orchestrator':
          applyNavEntry({ ...cur, view: 'mission_control' }, true);
          return;
        case 'mission_control':
        case 'agent_thread':
          applyNavEntry({ ...cur, view: 'mission_control' }, true);
          return;
        case 'automations':
        case 'workflows': {
          const nextAutoTab: AutomationsTab =
            explicitTab === 'routines' || explicitTab === 'mandates' || explicitTab === 'approvals' || explicitTab === 'workflows'
              ? explicitTab
              : target === 'workflows' ? 'workflows' : 'routines';
          applyNavEntry({ ...cur, view: 'automations', automationsTab: nextAutoTab }, true);
          return;
        }
        case 'inbox':
        case 'approvals':
        case 'overview': {
          if (explicitTab === 'alerts' || explicitTab === 'incidents' || explicitTab === 'queue') {
            setInboxTab(explicitTab);
          } else if (target === 'approvals') {
            setInboxTab('queue');
          }
          const nextAutoTab: AutomationsTab = target === 'overview' ? 'mandates' : 'approvals';
          applyNavEntry({ ...cur, view: 'automations', automationsTab: nextAutoTab }, true);
          return;
        }
        case 'plugins':
        case 'customizations':
        case 'marketplace':
        case 'workspace_tools': {
          const nextSub: CustomizationsSubView =
            explicitTab === 'skills_rules' ||
            explicitTab === 'custom_agents' ||
            explicitTab === 'mcp_servers' ||
            explicitTab === 'main'
              ? explicitTab
              : 'main';
          applyNavEntry({ ...cur, view: 'plugins', customSubView: nextSub }, true);
          return;
        }
        case 'knowledge':
        case 'repo_study':
        case 'documents':
          applyNavEntry({ ...cur, view: 'plugins', customSubView: 'skills_rules' }, true);
          return;
        case 'agents': {
          const nextAgentsTab: AgentsHubTab =
            explicitTab === 'team' ||
            explicitTab === 'studio' ||
            explicitTab === 'market' ||
            explicitTab === 'agents' ||
            explicitTab === 'teams' ||
            explicitTab === 'verticals' ||
            explicitTab === 'runs' ||
            explicitTab === 'herdr' ||
            explicitTab === 'grid'
              ? explicitTab
              : cur.agentsTab;
          applyNavEntry({ ...cur, view: 'agents', agentsTab: nextAgentsTab }, true);
          return;
        }
        case 'verticals':
        case 'runs':
        case 'herdr_fleet':
        case 'parallel_grid': {
          const nextAgentsTab: AgentsHubTab =
            explicitTab === 'agents' ||
            explicitTab === 'verticals' ||
            explicitTab === 'runs' ||
            explicitTab === 'herdr' ||
            explicitTab === 'grid'
              ? explicitTab
              : target === 'verticals' || target === 'runs'
                ? target
                : target === 'herdr_fleet'
                  ? 'herdr'
                  : target === 'parallel_grid'
                    ? 'grid'
                    : cur.agentsTab;
          applyNavEntry(
            { ...cur, view: 'plugins', customSubView: 'custom_agents', agentsTab: nextAgentsTab },
            true,
          );
          return;
        }
        case 'projects':
        case 'repositories':
        case 'tasks': {
          const nextProjTab: ProjectsHubTab =
            explicitTab === 'projects' || explicitTab === 'repositories' || explicitTab === 'tasks'
              ? explicitTab
              : target === 'repositories' || target === 'tasks'
                ? target
                : cur.projectsTab;
          applyNavEntry({ ...cur, view: 'projects', projectsTab: nextProjTab }, true);
          return;
        }
        case 'settings':
        case 'themes':
        case 'bench':
        case 'governance':
        case 'governor': {
          if (explicitTab === 'integrations') {
            applyNavEntry({ ...cur, view: 'plugins', customSubView: 'main' }, true);
            return;
          }
          const nextSettingsTab: SettingsHubTab =
            explicitTab === 'appearance' ||
            explicitTab === 'models' ||
            explicitTab === 'governance' ||
            explicitTab === 'runtime'
              ? explicitTab
              : explicitTab === 'team' || target === 'governance' || target === 'governor'
                ? 'governance'
                : target === 'themes'
                  ? 'appearance'
                  : target === 'bench'
                    ? 'models'
                    : cur.settingsTab;
          applyNavEntry({ ...cur, view: 'settings', settingsTab: nextSettingsTab }, true);
          return;
        }
        case 'swarm':
          applyNavEntry({ ...cur, view: 'swarm' }, true);
          return;
        case 'cloud':
        case 'cloud_overview':
        case 'cloud_ovh':
        case 'cloud_gcp':
        case 'cloud_deploys':
        case 'cloud_billing': {
          const nextCloudTab: CloudTab =
            explicitTab === 'overview' ||
            explicitTab === 'ovh' ||
            explicitTab === 'gcp' ||
            explicitTab === 'deploys' ||
            explicitTab === 'billing'
              ? explicitTab
              : target === 'cloud_ovh'
                ? 'ovh'
                : target === 'cloud_gcp'
                  ? 'gcp'
                  : target === 'cloud_deploys'
                    ? 'deploys'
                    : target === 'cloud_billing'
                      ? 'billing'
                      : cur.cloudTab;
          applyNavEntry({ ...cur, view: 'cloud', cloudTab: nextCloudTab }, true);
          return;
        }
        default:
          applyNavEntry({ ...cur, view: 'mission_control' }, true);
      }
    },
    [applyNavEntry],
  );

  const [paletteOpen, setPaletteOpen] = useState(false);
  const [paletteCommand, setPaletteCommand] = useState<{
    seq: number;
    action: PaletteQuickAction | 'open_conversation';
    sessionId?: string;
    projectId?: string;
    repositoryId?: string;
  } | null>(null);
  const [toastMsg, setToastMsg] = useState<string | null>(null);

  // Domain state fetched strictly from /api/v1/*
  const [projects, setProjects] = useState<Project[]>([]);
  const [repositories, setRepositories] = useState<Repository[]>([]);
  const [tasks, setTasks] = useState<Task[]>([]);
  const [agents, setAgents] = useState<Agent[]>([]);
  const [runs, setRuns] = useState<AgentRun[]>([]);
  const [approvals, setApprovals] = useState<Approval[]>([]);
  const [incidents, setIncidents] = useState<Incident[]>([]);
  const [notifications, setNotifications] = useState<TeamNotification[]>([]);
  const [documents, setDocuments] = useState<KnowledgeDocument[]>([]);
  const [integrations, setIntegrations] = useState<IntegrationPublic[]>([]);
  const [members, setMembers] = useState<UserPublic[]>([]);
  const [policies, setPolicies] = useState<GovernancePolicy[]>([]);
  const [budgets, setBudgets] = useState<BudgetLimit[]>([]);
  const [auditLogs, setAuditLogs] = useState<AuditEvent[]>([]);
  const [verticals, setVerticals] = useState<EngineeringVertical[]>([]);
  const [brainSessions, setBrainSessions] = useState<BrainSession[]>([]);
  const [orchestrationPlans, setOrchestrationPlans] = useState<OrchestrationPlan[]>([]);
  const [memoryEntries, setMemoryEntries] = useState<MemoryEntry[]>([]);
  const [modelRoutes, setModelRoutes] = useState<ModelRoute[]>([]);

  const showToast = useCallback((msg: string) => {
    setToastMsg(msg);
  }, []);

  const handleSelectTheme = useCallback(
    (nextId: AutCirThemeId) => {
      setThemeId(nextId);
      try {
        window.localStorage.setItem(THEME_STORAGE_KEY, nextId);
      } catch {
        // Ignore storage quota / sandbox restrictions.
      }
      showToast(`Theme: ${getThemeById(nextId).name}`);
    },
    [showToast],
  );

  useEffect(() => {
    if (!toastMsg) return;
    const t = setTimeout(() => setToastMsg(null), 4000);
    return () => clearTimeout(t);
  }, [toastMsg]);

  useEffect(() => {
    if (!desktop || !user || !window.kepler?.installWorkspaceUpdate) return;
    let active = true;
    const check = async () => {
      try {
        if (window.localStorage.getItem(WORKSPACE_AUTO_UPDATE_KEY) !== 'true') return;
        const { update, autoInstallSupported } = await api.checkWorkspaceUpdate();
        if (
          !active ||
          !autoInstallSupported ||
          !update?.verifiedInstallationAvailable ||
          window.localStorage.getItem(WORKSPACE_AUTO_UPDATE_KEY) !== 'true'
        )
          return;
        const installed = await window.kepler?.installWorkspaceUpdate?.(update.version);
        if (active && installed) showToast(`Verified Kepler ${installed.version} is installed. Restart when ready.`);
      } catch {
        // Keep the installed version on an unavailable feed or failed verification.
      }
    };
    void check();
    const timer = window.setInterval(() => void check(), 6 * 60 * 60 * 1000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [desktop, user, showToast]);

  const loadAuthStatus = useCallback(async () => {
    try {
      const { user: initialUser, authStatus: status } = await loadInitialWorkspaceSession(desktop);
      if (initialUser) setUser(initialUser);
      if (!desktop && initialUser) {
        try {
          const me = await api.getMe();
          setOrg(me.organization);
        } catch {
          // The login view is already handled by the unauthenticated status below.
        }
      }
      setAuthStatus(status);
      setAuthError(null);
    } catch (err) {
      setAuthError(err instanceof Error ? err.message : 'Unable to reach the Kepler server (/api/v1/auth/status)');
    }
  }, [desktop]);

  useEffect(() => {
    void loadAuthStatus();
  }, [loadAuthStatus]);

  const refreshAll = useCallback(async () => {
    if (!user) return;
    const requests: Promise<unknown>[] = [
      api.getMe().then((result) => setOrg(result.organization)),
      api.getProjects().then((result) => setProjects(result.projects)),
      api.getRepositories().then((result) => setRepositories(result.repositories)),
      api.getVerticals().then((result) => setVerticals(result.verticals)),
      api.getApprovals().then((result) => setApprovals(result.approvals)),
      api.getAgents().then((result) => setAgents(result.agents)),
      api.getTasks().then((result) => setTasks(result.tasks)),
      api.getRuns().then((result) => setRuns(result.runs)),
      api.getBrainSessions().then((result) => setBrainSessions(result.sessions)),
      api.getBrainPlans().then((result) => setOrchestrationPlans(result.plans)),
      api.getMemoryEntries().then((result) => setMemoryEntries(result.entries)),
      api.getDocuments().then((result) => setDocuments(result.documents)),
      api.getBudgets().then((result) => setBudgets(result.budgets)),
      api.getIntegrations().then((result) => setIntegrations(result.integrations)),
      api.getModelRoutes().then((result) => setModelRoutes(result.routes)),
    ];
    if (activeView === 'automations' || activeView === 'workflows') {
      requests.push(
        api.getIncidents().then((result) => setIncidents(result.incidents)),
        api.getNotifications().then((result) => setNotifications(result.notifications)),
      );
    }
    if (activeView === 'projects' || activeView === 'settings') {
      requests.push(api.getTeam().then((result) => setMembers(result.members)));
    }
    if (activeView === 'settings') {
      requests.push(
        api.getPolicies().then((result) => setPolicies(result.policies)),
        api.getAuditLogs().then((result) => setAuditLogs(result.auditLogs)),
      );
    }

    const results = await Promise.allSettled(requests);
    const error = results.find((result) => result.status === 'rejected')?.reason;
    if (error instanceof ApiError && error.status === 401) {
      setSessionToken(null, 'leave');
      setUser(null);
      void loadAuthStatus();
    } else if (error) {
      showToast(error instanceof Error ? error.message : 'Failed to load workspace data');
    }
  }, [activeView, user, loadAuthStatus, showToast]);

  useEffect(() => {
    if (user) void refreshAll();
  }, [user, refreshAll]);

  // Global keyboard shortcuts (Cmd/Ctrl+K Command Palette)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setPaletteOpen((v) => !v);
      } else if (e.key === 'Escape' && paletteOpen) {
        setPaletteOpen(false);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [paletteOpen]);

  async function handleLogout(): Promise<void> {
    try {
      await api.logout();
    } catch {
      // Clear local session regardless.
    }
    setSessionToken(null);
    setUser(null);
    void loadAuthStatus();
  }

  const activeTheme = getThemeById(themeId);

  if (authError) {
    return (
      <div className="cc-auth-page" data-cc-theme={themeId} data-cc-mode={activeTheme.mode}>
        <div className="cc-auth-card">
          <h1 className="cc-auth-title">Cannot connect to the Kepler workspace</h1>
          <p className="cc-auth-sub">{authError}</p>
          <button type="button" className="cc-btn cc-btn-primary kp-touch-btn" onClick={() => void loadAuthStatus()}>
            Retry Connection
          </button>
        </div>
      </div>
    );
  }

  if (!authStatus) {
    return (
      <div className="cc-auth-page" data-cc-theme={themeId} data-cc-mode={activeTheme.mode}>
        <div className="cc-auth-card" role="status">
          <KeplerMark size={48} />
          <h1 className="cc-auth-title">Kepler</h1>
          <p className="cc-auth-sub">Connecting to your workspace…</p>
        </div>
      </div>
    );
  }

  if (!user) {
    return (
      <AuthGate
        status={authStatus}
        theme={themeId}
        onSelectTheme={handleSelectTheme}
        onAuthenticated={(u) => setUser(u)}
      />
    );
  }

  const activeNavMeta = NAV_ITEMS.find((item) => item.id === activeView) ?? NAV_ITEMS[0];

  const triggerPaletteCommand = (
    action: PaletteQuickAction | 'open_conversation',
    extra?: { sessionId?: string; projectId?: string; repositoryId?: string },
  ) => {
    setPaletteCommand({ seq: Date.now() + Math.random(), action, ...extra });
  };

  const openContext = (target: ContextTarget): void => {
    if ('projectId' in target) setFocusedProjectId(target.projectId);
    switch (target.kind) {
      case 'project':
      case 'new-project':
        navigateTo('projects', 'projects');
        return;
      case 'tasks':
        setTaskFilter({ projectId: target.projectId, agentId: target.agentId, taskId: target.taskId });
        navigateTo('projects', 'tasks');
        return;
      case 'brain':
        setBrainFocus({ scope: target.scope, agentId: target.agentId });
        setBrainTab('notes');
        navigateTo('brain');
        return;
      case 'team':
        navigateTo('agents', 'teams');
        return;
      case 'agent':
        navigateTo('agents', 'agents');
        return;
      case 'new-agent':
        navigateTo('agents', 'studio');
        return;
      case 'agent-market':
        navigateTo('agents', 'market');
        return;
      case 'market':
        navigateTo('plugins');
        return;
    }
  };

  const workspaceContent = (
    <>
      {activeView === 'brain' && (
        <div className="kp-brain-shell">
          <div className="kp-ag-segmented" role="tablist" aria-label="Brain sections">
            {(['notes', 'plans'] as const).map((tab) => (
              <button key={tab} type="button" role="tab" aria-selected={brainTab === tab} className={`kp-ag-seg-btn ${brainTab === tab ? 'active' : ''}`} onClick={() => setBrainTab(tab)}>
                {tab === 'notes' ? 'Notes' : 'Plans'}
              </button>
            ))}
          </div>
          {brainTab === 'notes' ? (
            <BrainVault projects={projects} activeProjectId={focusedProjectId ?? null} focus={brainFocus} onToast={showToast} />
          ) : (
        <BrainView
          sessions={brainSessions}
          plans={orchestrationPlans}
          verticals={verticals}
          projects={projects}
          repositories={repositories}
          agents={agents}
          approvals={approvals}
          memoryEntries={memoryEntries}
          modelRoutes={modelRoutes}
          currentUser={user}
          onRefresh={refreshAll}
          onToast={showToast}
          onNavigate={(view) => navigateTo(view)}
          onWorkflowBrief={(projectId, text) => {
            setFocusedProjectId(projectId);
            navigateTo('workflows');
            setWorkflowBrief({ projectId, text });
          }}
        />
          )}
        </div>
      )}
      {activeView === 'cloud' && (
        <CloudView
          activeTab={cloudTab}
          onTabChange={(tab) => applyNavEntry({ ...navStateRef.current, cloudTab: tab }, true)}
          onRefresh={refreshAll}
        />
      )}
      {activeView === 'projects' && (
        <ProjectsHubView
          activeTab={projectsTab}
          onTabChange={(tab) => applyNavEntry({ ...navStateRef.current, projectsTab: tab }, true)}
          projects={projects}
          runs={runs}
          repositories={repositories}
          tasks={tasks}
          documents={documents}
          members={members}
          agents={agents}
          verticals={verticals}
          currentUser={user}
          focusedProjectId={focusedProjectId}
          taskFilter={taskFilter}
          onProjectAction={(projectId, action) => {
            setFocusedProjectId(projectId);
            navigateTo(action);
          }}
          onRefresh={refreshAll}
          onToast={showToast}
        />
      )}
    </>
  );

  return (
    <div className="cc-root" data-cc-theme={themeId} data-cc-mode={activeTheme.mode} style={{ colorScheme: activeTheme.mode }}>
      <MissionControlView
        activeView={activeView}
        focusedProjectId={focusedProjectId}
        onSelectProject={(projectId) => setFocusedProjectId(projectId ?? undefined)}
        onOpenProjectSpace={(projectId) => {
          setFocusedProjectId(projectId);
          navigateTo('projects', 'projects');
        }}
        projects={projects}
        repositories={repositories}
        verticals={verticals}
        plans={orchestrationPlans}
        approvals={approvals}
        incidents={incidents}
        notifications={notifications}
        brainSessions={brainSessions}
        agents={agents}
        tasks={tasks}
        runs={runs}
        documents={documents}
        memoryEntries={memoryEntries}
        budgets={budgets}
        integrations={integrations}
        members={members}
        policies={policies}
        auditLogs={auditLogs}
        appModelRoutes={modelRoutes}
        hubTabs={{
          automations: automationsTab,
          inbox: inboxTab,
          customSub: customSubView,
          projects: projectsTab,
          agents: agentsTab,
          settings: settingsTab,
        }}
        onChangeHubTab={(hub, tab) => {
          const cur = navStateRef.current;
          if (hub === 'automations') {
            applyNavEntry({ ...cur, view: 'automations', automationsTab: tab as AutomationsTab }, true);
          } else if (hub === 'inbox') {
            setInboxTab(tab as InboxHubTab);
          } else if (hub === 'customSub') {
            applyNavEntry({ ...cur, view: 'plugins', customSubView: tab as CustomizationsSubView }, true);
          } else if (hub === 'projects') {
            applyNavEntry({ ...cur, projectsTab: tab as ProjectsHubTab }, true);
          } else if (hub === 'agents') {
            applyNavEntry({ ...cur, agentsTab: tab as AgentsHubTab }, true);
          } else if (hub === 'settings') {
            applyNavEntry({ ...cur, settingsTab: tab as SettingsHubTab }, true);
          }
        }}
        currentUser={user}
        organizationName={org?.name ?? authStatus.organizationName}
        erosConfigured={authStatus.erosConfigured}
        themeId={themeId}
        onSelectTheme={handleSelectTheme}
        onOpenPalette={() => setPaletteOpen(true)}
        paletteOpen={paletteOpen}
        paletteCommand={paletteCommand}
        onNavigate={(view, tab) => navigateTo(view, tab)}
        onOpenContext={openContext}
        canGoBack={canGoBack}
        canGoForward={canGoForward}
        onGoBack={handleGoBack}
        onGoForward={handleGoForward}
        requestedView={isStudioView(activeView) ? activeView : 'module'}
        workspaceTitle={activeNavMeta.label}
        navigationRevision={navigationRevision}
        workspaceContent={workspaceContent}
        workflowBrief={workflowBrief}
        onWorkflowBrain={(projectId, sessionId) => {
          setFocusedProjectId(projectId);
          setActiveView('mission_control');
          if (sessionId) {
            triggerPaletteCommand('open_conversation', { sessionId, projectId });
          }
        }}
        desktop={desktop}
        onLogout={desktop ? undefined : () => void handleLogout()}
        onRefresh={refreshAll}
        onToast={showToast}
      />
      <CommandPalette
        open={paletteOpen}
        navItems={NAV_ITEMS}
        projects={projects}
        repositories={repositories}
        conversations={brainSessions}
        activeThemeId={themeId}
        onClose={() => setPaletteOpen(false)}
        onSelectView={(viewId) => navigateTo(viewId)}
        onSelectProject={(projectId) => {
          setFocusedProjectId(projectId);
          navigateTo('projects', 'projects');
        }}
        onSelectRepository={(repo) => {
          setFocusedProjectId(repo.projectId);
          setActiveView('mission_control');
          triggerPaletteCommand('new_conversation', {
            projectId: repo.projectId,
            repositoryId: repo.id,
          });
        }}
        onSelectConversation={(session) => {
          setActiveView('mission_control');
          triggerPaletteCommand('open_conversation', { sessionId: session.id });
        }}
        onSelectTheme={handleSelectTheme}
        onQuickAction={(action) => {
          if (action === 'open_marketplace') {
            navigateTo('plugins', 'main');
            return;
          }
          if (action === 'open_repo_study') {
            navigateTo('plugins', 'skills_rules');
            return;
          }
          if (action === 'open_playground') {
            navigateTo('plugins', 'custom_agents');
            return;
          }
          if (action === 'open_herdr_fleet') {
            navigateTo('automations', 'workflows');
            return;
          }
          if (action === 'new_conversation') {
            setActiveView('mission_control');
          }
          triggerPaletteCommand(action);
        }}
      />

      {toastMsg && <div className="cc-toast" role="status">{toastMsg}</div>}
    </div>
  );
}
