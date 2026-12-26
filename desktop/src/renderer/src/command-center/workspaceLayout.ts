import type {
  Agent,
  AgentRun,
  Approval,
  BudgetLimit,
  ClosedLoopWorkflow,
  HerdrSession,
  KnowledgeDocument,
  MemoryEntry,
  OrchestrationPlan,
  Project,
  Repository,
  Task,
} from '../../../shared/commandCenter';

export type RightSidebarTab = 'herdr' | 'brain' | 'market' | 'inspector' | 'plugins';

export type LeftNavGroupKey = 'conversations' | 'specialists' | 'workspace' | 'cloud' | 'backoffice';

export interface WorkspaceLayoutPrefs {
  leftOpen: boolean;
  leftWidth: number;
  rightOpen: boolean;
  rightWidth: number;
  rightTab: RightSidebarTab;
  /** Whether the terminal panel is open where no project is chosen. */
  terminalOpen: boolean;
  /** The projects whose terminal panel is open: each keeps its own. */
  terminalProjects?: string[];
  terminalHeight: number;
  collapsedGroups: Record<LeftNavGroupKey, boolean>;
  focusedProjectId: string | null;
  /** The model picked in the composer, kept across launches. "auto" is the built-in brain. */
  modelId?: string;
  routeId?: string;
  /** How hard a Claude model thinks, kept across launches. */
  effort?: string;
  /** Whether answers are read aloud, kept across launches. */
  readAloud?: boolean;
  /** The CLI that runs the next mission, kept across launches. */
  cliId?: string;
}

export const LAYOUT_STORAGE_KEY = 'kepler:workspace-layout:v3';

/**
 * Widths at which a sidebar stops sharing the row and floats over the work. The stylesheets use the
 * same numbers (`workspaceLayout.test.ts` fails when they drift): a sidebar that floats in CSS but
 * counts as docked in code never closes after a choice and covers what the person was doing.
 */
export const LEFT_OVERLAY_MAX = 819;
export const RIGHT_OVERLAY_MAX = 1023;

export function leftIsOverlay(): boolean {
  return window.matchMedia(`(max-width: ${LEFT_OVERLAY_MAX}px)`).matches;
}

export function rightIsOverlay(): boolean {
  return window.matchMedia(`(max-width: ${RIGHT_OVERLAY_MAX}px)`).matches;
}

export const LEFT_WIDTH_MIN = 228;
export const LEFT_WIDTH_MAX = 380;
export const RIGHT_WIDTH_MIN = 300;
export const RIGHT_WIDTH_MAX = 960;
export const TERMINAL_HEIGHT_MIN = 140;
export const TERMINAL_HEIGHT_MAX = 520;

export const DEFAULT_COLLAPSED_GROUPS: Record<LeftNavGroupKey, boolean> = {
  conversations: false,
  specialists: true,
  workspace: false,
  cloud: false,
  backoffice: true,
};

export const DEFAULT_LAYOUT_PREFS: WorkspaceLayoutPrefs = {
  leftOpen: true,
  leftWidth: 256,
  rightOpen: false,
  rightWidth: 540,
  rightTab: 'inspector',
  terminalOpen: false,
  terminalHeight: 224,
  collapsedGroups: { ...DEFAULT_COLLAPSED_GROUPS },
  focusedProjectId: null,
};

export function clampLeftWidth(width: number): number {
  if (!Number.isFinite(width)) return DEFAULT_LAYOUT_PREFS.leftWidth;
  return Math.max(LEFT_WIDTH_MIN, Math.min(LEFT_WIDTH_MAX, Math.round(width)));
}

export function clampRightWidth(width: number): number {
  if (!Number.isFinite(width)) return DEFAULT_LAYOUT_PREFS.rightWidth;
  return Math.max(RIGHT_WIDTH_MIN, Math.min(RIGHT_WIDTH_MAX, Math.round(width)));
}

export function clampTerminalHeight(height: number): number {
  if (!Number.isFinite(height)) return DEFAULT_LAYOUT_PREFS.terminalHeight;
  return Math.max(TERMINAL_HEIGHT_MIN, Math.min(TERMINAL_HEIGHT_MAX, Math.round(height)));
}

function isRightTab(value: unknown): value is RightSidebarTab {
  return (
    value === 'herdr' ||
    value === 'brain' ||
    value === 'market' ||
    value === 'inspector' ||
    value === 'plugins'
  );
}

export function parseLayoutPrefs(raw: string | null | undefined): WorkspaceLayoutPrefs {
  if (!raw) {
    return {
      ...DEFAULT_LAYOUT_PREFS,
      collapsedGroups: { ...DEFAULT_COLLAPSED_GROUPS },
    };
  }
  try {
    const parsed = JSON.parse(raw) as Partial<WorkspaceLayoutPrefs>;
    if (!parsed || typeof parsed !== 'object') {
      return { ...DEFAULT_LAYOUT_PREFS, collapsedGroups: { ...DEFAULT_COLLAPSED_GROUPS } };
    }
    const groups: Record<LeftNavGroupKey, boolean> = { ...DEFAULT_COLLAPSED_GROUPS };
    if (parsed.collapsedGroups && typeof parsed.collapsedGroups === 'object') {
      for (const key of Object.keys(DEFAULT_COLLAPSED_GROUPS) as LeftNavGroupKey[]) {
        const value = (parsed.collapsedGroups as Record<string, unknown>)[key];
        if (typeof value === 'boolean') groups[key] = value;
      }
    }
    return {
      leftOpen: typeof parsed.leftOpen === 'boolean' ? parsed.leftOpen : DEFAULT_LAYOUT_PREFS.leftOpen,
      leftWidth: typeof parsed.leftWidth === 'number' ? clampLeftWidth(parsed.leftWidth) : DEFAULT_LAYOUT_PREFS.leftWidth,
      rightOpen: typeof parsed.rightOpen === 'boolean' ? parsed.rightOpen : DEFAULT_LAYOUT_PREFS.rightOpen,
      rightWidth: typeof parsed.rightWidth === 'number' ? clampRightWidth(parsed.rightWidth) : DEFAULT_LAYOUT_PREFS.rightWidth,
      rightTab: isRightTab(parsed.rightTab) ? parsed.rightTab : DEFAULT_LAYOUT_PREFS.rightTab,
      terminalOpen: typeof parsed.terminalOpen === 'boolean' ? parsed.terminalOpen : DEFAULT_LAYOUT_PREFS.terminalOpen,
      terminalProjects: Array.isArray(parsed.terminalProjects) ? parsed.terminalProjects.filter((id) => typeof id === 'string') : [],
      terminalHeight:
        typeof parsed.terminalHeight === 'number'
          ? clampTerminalHeight(parsed.terminalHeight)
          : DEFAULT_LAYOUT_PREFS.terminalHeight,
      collapsedGroups: groups,
      focusedProjectId:
        typeof parsed.focusedProjectId === 'string' && parsed.focusedProjectId.trim().length > 0
          ? parsed.focusedProjectId.trim()
          : null,
      modelId: typeof parsed.modelId === 'string' && parsed.modelId.trim().length > 0 ? parsed.modelId : undefined,
      routeId: typeof parsed.routeId === 'string' && parsed.routeId.trim().length > 0 ? parsed.routeId : undefined,
      readAloud: parsed.readAloud === true || undefined,
      effort: typeof parsed.effort === 'string' && parsed.effort.length < 10 ? parsed.effort : undefined,
      cliId: typeof parsed.cliId === 'string' && parsed.cliId.trim().length > 0 ? parsed.cliId : undefined,
    };
  } catch {
    return { ...DEFAULT_LAYOUT_PREFS, collapsedGroups: { ...DEFAULT_COLLAPSED_GROUPS } };
  }
}

export function serializeLayoutPrefs(prefs: WorkspaceLayoutPrefs): string {
  return JSON.stringify({
    leftOpen: prefs.leftOpen,
    leftWidth: clampLeftWidth(prefs.leftWidth),
    rightOpen: prefs.rightOpen,
    rightWidth: clampRightWidth(prefs.rightWidth),
    rightTab: prefs.rightTab,
    terminalOpen: prefs.terminalOpen,
    terminalProjects: prefs.terminalProjects,
    terminalHeight: clampTerminalHeight(prefs.terminalHeight),
    collapsedGroups: prefs.collapsedGroups,
    focusedProjectId: prefs.focusedProjectId,
    modelId: prefs.modelId,
    routeId: prefs.routeId,
    readAloud: prefs.readAloud,
    effort: prefs.effort,
    cliId: prefs.cliId,
  });
}

export function isTerminalOpen(prefs: WorkspaceLayoutPrefs): boolean {
  return prefs.focusedProjectId ? Boolean(prefs.terminalProjects?.includes(prefs.focusedProjectId)) : prefs.terminalOpen;
}

/** Opens or closes the terminal panel of the chosen project only. */
export function withTerminalOpen(prefs: WorkspaceLayoutPrefs, open: boolean): WorkspaceLayoutPrefs {
  const project = prefs.focusedProjectId;
  if (!project) return { ...prefs, terminalOpen: open };
  const others = (prefs.terminalProjects ?? []).filter((id) => id !== project);
  return { ...prefs, terminalProjects: open ? [...others, project] : others };
}

export function toggleNavGroup(
  prefs: WorkspaceLayoutPrefs,
  group: LeftNavGroupKey,
): WorkspaceLayoutPrefs {
  return {
    ...prefs,
    collapsedGroups: {
      ...prefs.collapsedGroups,
      [group]: !prefs.collapsedGroups[group],
    },
  };
}

export type WorkspaceShortcutAction =
  | 'palette'
  | 'toggleLeft'
  | 'toggleRight'
  | 'toggleTerminal'
  | 'toggleThemes'
  | null;

export function matchWorkspaceShortcut(event: {
  metaKey: boolean;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  key: string;
}): WorkspaceShortcutAction {
  const mod = event.metaKey || event.ctrlKey;
  if (!mod || event.altKey) return null;
  const k = event.key.toLowerCase();
  if (!event.shiftKey && k === 'k') return 'palette';
  if (!event.shiftKey && k === 'b') return 'toggleLeft';
  if (!event.shiftKey && (k === '.' || k === '\\')) return 'toggleRight';
  if (!event.shiftKey && k === 'j') return 'toggleTerminal';
  if (event.shiftKey && k === 't') return 'toggleThemes';
  return null;
}

export interface AdaptiveRightContextInput {
  focusedProjectId?: string | null;
  activeView: string;
  projects: Project[];
  repositories: Repository[];
  agents: Agent[];
  herdrSessions: HerdrSession[];
  tasks: Task[];
  runs: AgentRun[];
  approvals: Approval[];
  closedLoopWorkflows: ClosedLoopWorkflow[];
  plans: OrchestrationPlan[];
  memoryEntries: MemoryEntry[];
  documents: KnowledgeDocument[];
  budgets: BudgetLimit[];
  activePlan?: OrchestrationPlan | null;
  activeWorkflow?: ClosedLoopWorkflow | null;
  activeSession?: HerdrSession | null;
}

export interface AdaptiveRightContext {
  currentProject: Project | null;
  projectRepos: Repository[];
  primaryRepo: Repository | null;
  branchName: string;
  projectAgents: Agent[];
  activeSessions: HerdrSession[];
  projectTasks: Task[];
  openTaskCount: number;
  inProgressTaskCount: number;
  doneTaskCount: number;
  projectRuns: AgentRun[];
  activeRunCount: number;
  pendingApprovals: Approval[];
  pendingWorkflowApprovals: ClosedLoopWorkflow[];
  totalPendingApprovals: number;
  contextMemories: MemoryEntry[];
  fileReferences: Array<{ id: string; label: string; kind: 'doc' | 'artifact' | 'repo'; meta: string }>;
  budgetSummary: {
    hasBudgets: boolean;
    totalSpendUsd: number;
    totalLimitUsd: number;
    utilizationPct: number;
  };
  contextSubjectLabel: string;
}

export function deriveRightContext(input: AdaptiveRightContextInput): AdaptiveRightContext {
  // The project the owner chose wins: a terminal or plan of another one never takes over the screen.
  const effectiveProjectId =
    input.focusedProjectId ??
    input.activeWorkflow?.projectId ??
    input.activePlan?.projectId ??
    input.activeSession?.projectId ??
    input.projects[0]?.id ??
    null;

  const currentProject =
    (effectiveProjectId ? input.projects.find((p) => p.id === effectiveProjectId) : null) ??
    input.projects[0] ??
    null;

  const projectRepos = currentProject
    ? input.repositories.filter((r) => r.projectId === currentProject.id)
    : input.repositories;

  // Never another project's repository: a project without one shows none.
  const primaryRepo = projectRepos.find((r) => r.id === input.activeWorkflow?.repositoryId) ?? projectRepos[0] ?? null;

  const branchName = primaryRepo?.defaultBranch || 'main';

  const projectAgents = currentProject
    ? input.agents.filter((a) => !a.assignedProjectId || a.assignedProjectId === currentProject.id)
    : input.agents;

  const scopedSessions = currentProject
    ? input.herdrSessions.filter((s) => !s.projectId || s.projectId === currentProject.id)
    : input.herdrSessions;
  const activeSessions = scopedSessions.filter((s) => s.state !== 'stopped');

  const projectTasks = currentProject
    ? input.tasks.filter((t) => t.projectId === currentProject.id)
    : input.tasks;
  const openTaskCount = projectTasks.filter((t) => t.status !== 'done').length;
  const inProgressTaskCount = projectTasks.filter((t) => t.status === 'in_progress').length;
  const doneTaskCount = projectTasks.filter((t) => t.status === 'done').length;

  const projectRuns = currentProject
    ? input.runs.filter((r) => !r.projectId || r.projectId === currentProject.id)
    : input.runs;
  const activeRunCount = projectRuns.filter((r) => r.status === 'running' || r.status === 'queued').length;

  const pendingApprovals = input.approvals.filter(
    (a) => a.status === 'pending' && (!currentProject || !a.projectId || a.projectId === currentProject.id),
  );
  const pendingWorkflowApprovals = input.closedLoopWorkflows.filter(
    (w) =>
      w.currentStage === 'awaiting_authorization' &&
      (!currentProject || w.projectId === currentProject.id),
  );
  const totalPendingApprovals = pendingApprovals.length + pendingWorkflowApprovals.length;

  const contextMemories = (
    currentProject
      ? input.memoryEntries.filter((m) => !m.projectId || m.projectId === currentProject.id)
      : input.memoryEntries
  ).slice(0, 8);

  const fileReferences: AdaptiveRightContext['fileReferences'] = [];
  if (input.activeWorkflow) {
    fileReferences.push({
      id: `wf-plan-${input.activeWorkflow.id}`,
      label: 'implementation_plan.md',
      kind: 'artifact',
      meta: input.activeWorkflow.currentStage.replaceAll('_', ' '),
    });
  }
  if (input.activePlan) {
    fileReferences.push({
      id: `plan-task-${input.activePlan.id}`,
      label: 'task.md',
      kind: 'artifact',
      meta: `${input.activePlan.steps.length} orchestrated steps`,
    });
  }
  if (input.activeSession) {
    fileReferences.push({
      id: `session-log-${input.activeSession.id}`,
      label: `${input.activeSession.paneId}.log`,
      kind: 'artifact',
      meta: `${input.activeSession.cliName} · ${input.activeSession.terminalBuffer.length} lines`,
    });
  }
  for (const repo of projectRepos.slice(0, 3)) {
    fileReferences.push({
      id: `repo-${repo.id}`,
      label: repo.fullName,
      kind: 'repo',
      meta: `${repo.defaultBranch} · ${repo.localPath ? 'local' : repo.syncStatus}`,
    });
  }
  const projectDocs = currentProject
    ? input.documents.filter((d) => !d.projectId || d.projectId === currentProject.id)
    : input.documents;
  for (const doc of projectDocs.slice(0, 4)) {
    fileReferences.push({
      id: `doc-${doc.id}`,
      label: doc.title,
      kind: 'doc',
      meta: doc.category.replaceAll('_', ' '),
    });
  }

  const relevantBudgets = currentProject
    ? input.budgets.filter((b) => b.scope === 'organization' || b.scopeId === currentProject.id)
    : input.budgets;
  const totalSpendUsd = relevantBudgets.reduce((sum, b) => sum + (b.spentUsd || 0), 0);
  const totalLimitUsd = relevantBudgets.reduce((sum, b) => sum + (b.monthlyLimitUsd || 0), 0);
  const utilizationPct =
    totalLimitUsd > 0 ? Math.min(100, Math.round((totalSpendUsd / totalLimitUsd) * 100)) : 0;

  let contextSubjectLabel = currentProject ? currentProject.name : 'Workspace Context';
  if (input.activeView === 'workflows') {
    contextSubjectLabel = 'Workflow Studio';
  } else if (input.activeWorkflow) {
    contextSubjectLabel = input.activeWorkflow.title;
  } else if (input.activePlan) {
    contextSubjectLabel = input.activePlan.objective;
  } else if (input.activeSession) {
    contextSubjectLabel = `${input.activeSession.cliName} · ${input.activeSession.paneId}`;
  }

  return {
    currentProject,
    projectRepos,
    primaryRepo,
    branchName,
    projectAgents,
    activeSessions,
    projectTasks,
    openTaskCount,
    inProgressTaskCount,
    doneTaskCount,
    projectRuns,
    activeRunCount,
    pendingApprovals,
    pendingWorkflowApprovals,
    totalPendingApprovals,
    contextMemories,
    fileReferences,
    budgetSummary: {
      hasBudgets: relevantBudgets.length > 0,
      totalSpendUsd,
      totalLimitUsd,
      utilizationPct,
    },
    contextSubjectLabel,
  };
}

/** What to remember: a sidebar that a narrow window closed is not one that the person closed. */
export function prefsToKeep(now: WorkspaceLayoutPrefs, saved: WorkspaceLayoutPrefs, narrowLeft: boolean, narrowRight: boolean): WorkspaceLayoutPrefs {
  return {
    ...now,
    leftOpen: narrowLeft ? saved.leftOpen : now.leftOpen,
    rightOpen: narrowLeft || narrowRight ? saved.rightOpen : now.rightOpen,
  };
}
