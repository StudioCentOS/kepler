import { WORKSPACE_AUTO_UPDATE_KEY } from '../../../shared/workspaceTools';
import { useCallback, useEffect, useRef, useState, type ReactElement } from 'react';
import {
  Bot,
  Brain,
  Cloud,
  Globe,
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
import { ViewSkeleton } from './components/UiStates';
import { bringPages, lazyPage, whenIdle } from './lazyPage';
import { TeamDialog } from './components/TeamDialog';
import { CommandPalette, type PaletteQuickAction } from './components/CommandPalette';
import type { AgentsHubTab } from './views/AgentsHubView';
import type { BrainFocus } from './views/BrainVault';
import type { ContextTarget } from './contextMenu';
import type { TaskFilter } from './taskTree';
import type { AutomationsTab } from './views/AutomationsView';
import type { CustomizationsSubView } from './views/CustomizationsView';
import type { InboxHubTab } from './views/InboxHubView';
import { MissionControlView } from './views/MissionControlView';
import { TasksView } from './views/TasksView';
import { useThemeRequests } from './appRequests';
import { withStreamConversations } from './agentManagerHelpers';
import { hashOf, placeOf, showAddress, useAddress, useChatAddress, useProjectAddress, type Place } from './place';
import { useSteps } from './steps';
import { remember, useTabState } from './tabMemory';
import type { SettingsHubTab } from './views/SettingsHubView';
import {
  THEME_STORAGE_KEY,
  getThemeById,
  DEFAULT_WORKSPACE_THEME,
  resolveThemeId,
  type AutCirThemeId,
} from './themes';
import { useDocumentTheme } from './documentTheme';

const LibraryView = lazyPage(() => import('./views/LibraryView').then((m) => m.LibraryView), <ViewSkeleton />);
const PlansView = lazyPage(() => import('./views/PlansView').then((m) => m.PlansView), <ViewSkeleton />);
const BrainVault = lazyPage(() => import('./views/BrainVault').then((m) => m.BrainVault), <ViewSkeleton />);
const BrowserView = lazyPage(() => import('./views/BrowserView').then((m) => m.BrowserView), <ViewSkeleton />);
const CloudView = lazyPage(() => import('./views/CloudView').then((m) => m.CloudView), <ViewSkeleton />);

export type NavView =
  | 'brain'
  | 'orchestrator'
  | 'agents'
  | 'mission_control'
  | 'automations'
  | 'swarm'
  | 'plugins'
  | 'tasks'
  | 'workflows'
  | 'settings'
  | 'cloud'
  | 'browser';

interface NavHistoryEntry {
  view: NavView;
  automationsTab: AutomationsTab;
  customSubView: CustomizationsSubView;
  agentsTab: AgentsHubTab;
  settingsTab: SettingsHubTab;
}

const NAV_ITEMS: Array<{ id: NavView; label: string; group: string; icon: typeof Workflow }> = [
  { id: 'brain', label: 'Brain', group: 'Workspace', icon: Brain },
  { id: 'orchestrator', label: 'Orchestrator', group: 'Workspace', icon: Network },
  { id: 'agents', label: 'Agents', group: 'Workspace', icon: Bot },
  { id: 'mission_control', label: 'Conversations', group: 'Threads', icon: MessageSquare },
  { id: 'tasks', label: 'Tasks', group: 'Engineering', icon: FolderKanban },
  { id: 'cloud', label: 'Cloud', group: 'System', icon: Cloud },
  { id: 'browser', label: 'Browser', group: 'System', icon: Globe },
  { id: 'automations', label: 'Automations', group: 'System', icon: Workflow },
  { id: 'plugins', label: 'Plugins', group: 'System', icon: Puzzle },
  { id: 'settings', label: 'Settings', group: 'System', icon: Settings },
];

const isNavView = (value: unknown): value is NavView => NAV_ITEMS.some((item) => item.id === value);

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

/** Before the first render: a page named in the address wins over the one this tab remembers. */
function openedPlace(): Place | null {
  const place = placeOf(window.location.hash);
  if (!place) return null;
  remember('board', place === 'board');
  remember('view', place === 'board' ? 'mission_control' : place === 'inbox' ? 'automations' : place);
  return place;
}

export function CommandCenterApp(): ReactElement {
  const [firstPlace] = useState(openedPlace);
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

  const [activeView, updateActiveView] = useTabState<NavView>('view', 'mission_control', isNavView);
  const [automationsTab, setAutomationsTab] = useState<AutomationsTab>(firstPlace === 'inbox' ? 'approvals' : 'routines');
  const [inboxTab, setInboxTab] = useState<InboxHubTab>('queue');
  const [customSubView, setCustomSubView] = useState<CustomizationsSubView>('main');
  const [agentsTab, setAgentsTab] = useState<AgentsHubTab>(firstPlace === 'agents' ? 'now' : 'team');
  const [settingsTab, setSettingsTab] = useState<SettingsHubTab>('appearance');
  const [focusedProjectId, setFocusedProjectId] = useState<string>();
  const [teamOf, setTeamOf] = useState<Project | null>(null);
  const [brainTab, setBrainTab] = useState<'notes' | 'plans' | 'library'>('notes');
  const [skillSeed, setSkillSeed] = useState('');
  const [brainFocus, setBrainFocus] = useState<BrainFocus>();
  const [taskFilter, setTaskFilter] = useState<TaskFilter>();
  const [workflowBrief, setWorkflowBrief] = useState<{ projectId: string; text: string }>();
  const [navigationRevision, setNavigationRevision] = useState(0);

  const initialEntry: NavHistoryEntry = {
    view: activeView,
    automationsTab,
    customSubView: 'main',
    agentsTab: firstPlace === 'agents' ? 'now' : 'team',
    settingsTab: 'appearance',
  };
  const steps = useSteps<NavHistoryEntry>(initialEntry, (entry) => showEntry(entry));

  const navStateRef = useRef<NavHistoryEntry>(initialEntry);
  navStateRef.current = {
    view: activeView,
    automationsTab,
    customSubView,
    agentsTab,
    settingsTab,
  };

  const showEntry = useCallback((entry: NavHistoryEntry) => {
    if (entry.view !== 'workflows' && entry.view !== 'automations') {
      setWorkflowBrief(undefined);
    }
    // Two changes made by one click must build on each other, not on the last render.
    navStateRef.current = entry;
    updateActiveView(entry.view);
    setAutomationsTab(entry.automationsTab);
    setCustomSubView(entry.customSubView);
    setAgentsTab(entry.agentsTab);
    setSettingsTab(entry.settingsTab);
    setNavigationRevision((revision) => revision + 1);
  }, []);

  const { step, canGoBack, canGoForward, goBack: handleGoBack, goForward: handleGoForward } = steps;

  const applyNavEntry = useCallback((entry: NavHistoryEntry, pushHistory = true) => {
    if (pushHistory) step(navStateRef.current, entry);
    showEntry(entry);
  }, [step, showEntry]);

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
            explicitTab === 'now' ||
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
        case 'tasks': {
          applyNavEntry({ ...cur, view: 'tasks' }, true);
          return;
        }
        case 'projects':
        case 'repositories':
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
            explicitTab === 'runtime' ||
            explicitTab === 'projects'
              ? explicitTab
              : target === 'projects' || target === 'repositories'
                ? 'projects'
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
        case 'browser':
          applyNavEntry({ ...cur, view: target }, true);
          return;
        case 'cloud':
        case 'cloud_overview':
        case 'cloud_ovh':
        case 'cloud_gcp':
        case 'cloud_deploys':
        case 'cloud_billing':
          applyNavEntry({ ...cur, view: 'cloud' }, true);
          return;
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
  const openPlace = useCallback(
    (place: Place) => {
      if (place !== 'board') navigateTo(place, place === 'agents' ? 'now' : undefined);
      else setPaletteCommand((last) => ({ seq: (last?.seq ?? 0) + 1, action: 'open_task_board' }));
    },
    [navigateTo],
  );
  useAddress(openPlace);
  const inboxOpen = automationsTab === 'approvals';
  const signedIn = user !== null;
  useEffect(() => {
    if (!signedIn) return;
    // The first answers of the server come before the pages nobody has asked for yet.
    const timer = setTimeout(() => void bringPages(whenIdle), 1500);
    return () => clearTimeout(timer);
  }, [signedIn]);
  useEffect(() => {
    // The chat and the board share a view: the view itself says which of the two is open.
    if (activeView !== 'mission_control') showAddress(hashOf(activeView, inboxOpen));
  }, [activeView, inboxOpen]);
  const [toastMsg, setToastMsg] = useState<string | null>(null);

  // Domain state fetched strictly from /api/v1/*
  const [projects, setProjects] = useState<Project[]>([]);
  const openProject = useCallback(
    (project: Project) => {
      setFocusedProjectId(project.id);
      navigateTo('mission_control');
    },
    [navigateTo],
  );
  useProjectAddress(projects, openProject);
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
  const [governanceOpen, setGovernanceOpen] = useState(false);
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

  useThemeRequests(handleSelectTheme);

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
      Promise.all([api.getBrainSessions(), api.listStreamSessions().catch(() => null)]).then(([own, streams]) =>
        setBrainSessions(withStreamConversations(own.sessions, streams?.sessions ?? []))),
      api.getBrainPlans().then((result) => setOrchestrationPlans(result.plans)),
      api.getMemoryEntries().then((result) => setMemoryEntries(result.entries)),
      api.getDocuments().then((result) => setDocuments(result.documents)),
      api.getBudgets().then((result) => setBudgets(result.budgets)),
      api.getIntegrations().then((result) => setIntegrations(result.integrations)),
      api.getModelRoutes().then((result) => setModelRoutes(result.routes)),
      // Every view can open the settings over itself, and a project there names its people.
      api.getTeam().then((result) => setMembers(result.members)),
    ];
    if (activeView === 'automations' || activeView === 'workflows') {
      requests.push(
        api.getIncidents().then((result) => setIncidents(result.incidents)),
        api.getNotifications().then((result) => setNotifications(result.notifications)),
      );
    }
    // The settings open over any view, so what counts is that the page is on screen.
    if (activeView === 'settings' || governanceOpen) {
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
  }, [activeView, governanceOpen, user, loadAuthStatus, showToast]);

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

  const triggerPaletteCommand = (
    action: PaletteQuickAction | 'open_conversation',
    extra?: { sessionId?: string; projectId?: string; repositoryId?: string; prompt?: string },
  ) => {
    setPaletteCommand({ seq: Date.now() + Math.random(), action, ...extra });
  };

  // `#chat=…`: the conversation `kepler do` just began, or one of a link.
  useChatAddress((sessionId) => {
    triggerPaletteCommand('open_conversation', { sessionId });
    navigateTo('mission_control');
  });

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

  const openContext = (target: ContextTarget): void => {
    if ('projectId' in target) setFocusedProjectId(target.projectId);
    switch (target.kind) {
      case 'project':
      case 'new-project':
        navigateTo('settings', 'projects');
        return;
      case 'tasks':
        // A project's board is the Task board; the list is for one agent's tasks or one card.
        if (!target.agentId && !target.taskId) {
          openPlace('board');
          return;
        }
        setTaskFilter({ projectId: target.projectId, agentId: target.agentId, taskId: target.taskId });
        navigateTo('tasks');
        return;
      case 'brain':
        setBrainFocus({ scope: target.scope, agentId: target.agentId });
        setBrainTab('notes');
        navigateTo('brain');
        return;
      case 'team':
        setTeamOf(projects.find((project) => project.id === target.projectId) ?? null);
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
          <header className="kp-ag-auto-top">
          <h1 className="kp-view-title">Brain</h1>
          <div className="kp-ag-segmented" role="tablist" aria-label="Brain sections">
            {(['notes', 'plans', 'library'] as const).map((tab) => (
              <button key={tab} type="button" role="tab" aria-selected={brainTab === tab} className={`kp-ag-seg-btn ${brainTab === tab ? 'active' : ''}`} onClick={() => setBrainTab(tab)}>
                {{ notes: 'Notes', plans: 'Plans', library: 'Library' }[tab]}
              </button>
            ))}
          </div>
          </header>
          {brainTab === 'notes' ? (
            <BrainVault projects={projects} activeProjectId={focusedProjectId ?? null} focus={brainFocus} onToast={showToast} />
          ) : brainTab === 'library' ? (
            <LibraryView
              seed={skillSeed}
              onSeedUsed={() => setSkillSeed('')}
              onUse={(prompt) => {
                setActiveView('mission_control');
                triggerPaletteCommand('new_conversation', { projectId: focusedProjectId, prompt });
              }}
              onToast={showToast}
            />
          ) : (
            <PlansView
              projects={projects}
              runs={runs}
              verticals={verticals}
              onOpenConversation={(sessionId) => {
                setActiveView('mission_control');
                triggerPaletteCommand('open_conversation', { sessionId });
              }}
              onAsk={() => {
                setActiveView('mission_control');
                triggerPaletteCommand('new_conversation', { projectId: focusedProjectId });
              }}
              onRepeat={(projectId, text) => {
                setFocusedProjectId(projectId);
                navigateTo('workflows');
                setWorkflowBrief({ projectId, text });
              }}
              onTeach={(text) => {
                setSkillSeed(text);
                setBrainTab('library');
              }}
              onStarted={() => void refreshAll()}
              onToast={showToast}
            />
          )}
        </div>
      )}
      {activeView === 'cloud' && (
        <CloudView
          projects={projects}
          canSpend={user.role === 'owner' || user.role === 'admin'}
          onRefresh={refreshAll}
        />
      )}
      {activeView === 'browser' && <BrowserView canChoose={user.role === 'owner' || user.role === 'admin'} />}
      {activeView === 'tasks' && (
        <TasksView
          treeFilter={taskFilter}
          tasks={tasks}
          projects={projects}
          repositories={repositories}
          members={members}
          agents={agents}
          currentUser={user}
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
        onProjectAction={(projectId, action) => {
          setFocusedProjectId(projectId);
          navigateTo(action);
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
        onGovernanceOpen={setGovernanceOpen}
        appModelRoutes={modelRoutes}
        hubTabs={{
          automations: automationsTab,
          inbox: inboxTab,
          customSub: customSubView,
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
          } else if (hub === 'agents') {
            applyNavEntry({ ...cur, agentsTab: tab as AgentsHubTab }, true);
          } else if (hub === 'settings') {
            applyNavEntry({ ...cur, settingsTab: tab as SettingsHubTab }, true);
          }
        }}
        currentUser={user}
        organizationName={org?.name ?? 'Kepler'}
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
      {teamOf && (
        <TeamDialog
          project={teamOf}
          verticals={verticals}
          onClose={() => setTeamOf(null)}
          onSaved={() => {
            setTeamOf(null);
            showToast(`The team of ${teamOf.name} is saved.`);
            void refreshAll();
          }}
        />
      )}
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
          navigateTo('settings', 'projects');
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
