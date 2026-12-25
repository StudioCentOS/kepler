import type {
  Approval,
  BrainSession,
  ClosedLoopWorkflow,
  EngineeringVertical,
  HerdrCliProfile,
  HerdrSession,
  OrchestrationPlan,
  OrchestrationStep,
  PortfolioSignal,
  Project,
  Repository,
} from '../../../shared/commandCenter';

export type StatusTone = 'ok' | 'warn' | 'danger' | 'info' | 'muted';

export interface WorkspaceMissionItem {
  id: string;
  kind: 'workflow' | 'plan' | 'chat';
  title: string;
  status: string;
  subtitle: string;
  timestamp: string;
  repositoryId?: string;
}

export interface WorkspaceGroup {
  id: string;
  name: string;
  repositoryId?: string;
  projectId?: string;
  provider?: string;
  missions: WorkspaceMissionItem[];
}

/**
 * What pressing a project opens: its most recent chat, or a new conversation when it has none.
 * Plans and workflows are not a chat, so they never stand in for one.
 */
export function projectChatTarget(group: WorkspaceGroup): { kind: 'chat'; id: string } | null {
  let latest: WorkspaceMissionItem | undefined;
  for (const mission of group.missions) {
    if (mission.kind !== 'chat') continue;
    const at = Date.parse(mission.timestamp);
    const best = latest ? Date.parse(latest.timestamp) : Number.NEGATIVE_INFINITY;
    if (!latest || (Number.isFinite(at) ? at : Number.NEGATIVE_INFINITY) > (Number.isFinite(best) ? best : Number.NEGATIVE_INFINITY)) {
      latest = mission;
    }
  }
  return latest ? { kind: 'chat', id: latest.id } : null;
}

export interface SlashWorkflowItem {
  command: string;
  title: string;
  description: string;
  mode: 'planning' | 'fast' | 'action';
  actionId?: 'swarm' | 'spawn_squad' | 'probe' | 'mandate' | 'open_browser' | 'btw';
  verticalId?: string;
  templatePrompt?: string;
}

export interface MentionItem {
  id: string;
  kind: 'vertical' | 'cli' | 'repo';
  token: string;
  label: string;
  meta: string;
}

export interface ComposerTrigger {
  kind: '@' | '/';
  query: string;
  startIndex: number;
}

export interface ExecutionLaneGroup {
  lane: number;
  steps: OrchestrationStep[];
}

export type { ArtifactComment } from '../../../shared/commandCenter';

export interface PlanArtifactSection {
  key: string;
  heading: string;
  badge?: string;
  lines: string[];
}

/** What "Write the documentation" asks: pages somebody can check against the code, not praise of it. */
export const DOCUMENTATION_WORKFLOW: SlashWorkflowItem = {
  command: '/docs',
  title: 'Write the documentation of this project',
  description: 'One page for who arrives today and one drawing of how the parts hold together, read from the code',
  mode: 'planning',
  templatePrompt:
    'Write the documentation of this project for somebody who arrives today, in one order. docs/OVERVIEW.md: what it does, how to start it and test it with commands that are in the project, what each folder holds. docs/ARCHITECTURE.md: the parts and who calls whom, with one Mermaid flowchart, and the file where each part begins. Every path and command must exist in the code; what the code does not say is left out. If a page is already there, correct it and keep what is still true. The check reads every path the two pages name and fails when one does not exist.',
};

export const SLASH_WORKFLOWS: SlashWorkflowItem[] = [
  {
    command: '/swarm',
    title: 'Swarm Coordinator & Shared Message Board',
    description: 'Launch parallel independent specialists + Live Browser Verifier communicating via the Swarm Message Board',
    mode: 'planning',
    actionId: 'swarm',
    templatePrompt: '/swarm ',
  },
  {
    command: '/browser',
    title: 'Live Browser Production Verifier & Chrome MCP',
    description: 'Open /browser, run live HTTP/DOM/SEO/robots.txt verification, and bridge Chrome DevTools MCP',
    mode: 'action',
    actionId: 'open_browser',
    templatePrompt: '/browser ',
  },
  {
    command: '/btw',
    title: 'Side Question (Non-Blocking)',
    description: 'Ask a quick side question in the Right Sidebar without interrupting the active mission thread',
    mode: 'fast',
    actionId: 'btw',
    templatePrompt: '/btw ',
  },
  {
    command: '/plan',
    title: 'Multi-Vertical Rollout Plan',
    description: 'Decompose a feature across Central Brain DAG and dispatch parallel Herdr CLIs',
    mode: 'planning',
    templatePrompt:
      'Design and implement an end-to-end feature across backend API, frontend UI, database migration, and automated regression tests.',
  },
  DOCUMENTATION_WORKFLOW,
  {
    command: '/squad',
    title: 'Launch 3-Agent Parallel Squad',
    description: 'Spawn V02 Backend, V03 Frontend, and V04 Security side-by-side on Herdr CLIs',
    mode: 'action',
    actionId: 'spawn_squad',
  },
  {
    command: '/security-audit',
    title: 'Security, RBAC & SBOM Audit',
    description: 'Route V04 Security to verify auth guards, secret hygiene, and CycloneDX SBOM findings',
    mode: 'planning',
    verticalId: 'v04-security',
    templatePrompt:
      'Audit authentication middleware, RBAC enforcement across all /api/v1 endpoints, secret redaction, and CycloneDX SBOM vulnerabilities.',
  },
  {
    command: '/ci-triage',
    title: 'CI/CD Pipeline Triage',
    description: 'Diagnose flaky builds, failing tests, and deployment bottlenecks with V05 DevOps',
    mode: 'planning',
    verticalId: 'v05-devops',
    templatePrompt:
      'Inspect failing CI checks, dependency drift, and build pipeline latency, then produce a verified remediation plan.',
  },
  {
    command: '/release-check',
    title: 'Release Readiness & Rollback Gate',
    description: 'Run V12 Release verification checklist, smoke checks, and rollback validation',
    mode: 'planning',
    verticalId: 'v12-release',
    templatePrompt:
      'Verify release readiness across unit tests, production bundle integrity, SBOM compliance, and zero-downtime rollback strategy.',
  },
  {
    command: '/probe',
    title: 'Live 9-Service Capability Probe',
    description: 'Check vLLM/SGLang, OSV-Scanner, Trivy, OTLP, Herdr, EROS, GitHub, and OpenHands',
    mode: 'action',
    actionId: 'probe',
  },
  {
    command: '/mandate',
    title: 'Assign Permanent Repo Mandate',
    description: 'Configure continuous Governor monitoring and closed-loop execution for a repository',
    mode: 'action',
    actionId: 'mandate',
  },
];

export function toneForStatus(status: string): StatusTone {
  if (
    [
      'connected',
      'completed',
      'verified',
      'memory_updated',
      'pr_created',
      'pr_ready',
      'promoted_active',
      'multi_repo_verified',
      'idle',
      'running',
      'active',
      'full_session_resume',
      'live_herdr_cli',
      'ok',
      'approved',
      'ready',
    ].includes(status)
  ) {
    return 'ok';
  }
  if (
    [
      'awaiting_authorization',
      'awaiting_input',
      'waiting',
      'degraded',
      'unconfigured',
      'local_only',
      'pilot_single_repo',
      'blocked_no_live_benchmark',
      'tie_requires_human',
      'paused',
      'terminal_state_only',
      'runtime_unavailable',
      'pending',
    ].includes(status)
  ) {
    return 'warn';
  }
  if (
    [
      'failed',
      'unreachable',
      'not_installed',
      'halted_budget',
      'blocked_policy_failure',
      'not_yet_proven',
      'stopped',
      'rejected',
      'blocked',
    ].includes(status)
  ) {
    return 'danger';
  }
  return 'info';
}

export function humanStatus(status: string): string {
  return status.replace(/_/g, ' ');
}

export function formatRelativeTime(iso?: string, nowMs = Date.now()): string {
  if (!iso) return 'now';
  const parsed = Date.parse(iso);
  if (Number.isNaN(parsed)) return '';
  const diffSec = Math.max(0, Math.floor((nowMs - parsed) / 1000));
  if (diffSec < 60) return 'now';
  const diffMin = Math.floor(diffSec / 60);
  // The words are too short for the catalog of the languages: the browser knows them.
  const language = globalThis.document?.documentElement.lang || 'en';
  const ago = (count: number, unit: 'minute' | 'hour' | 'day'): string =>
    new Intl.RelativeTimeFormat(language, { style: 'narrow' }).format(-count, unit);
  if (diffMin < 60) return ago(diffMin, 'minute');
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return ago(diffHr, 'hour');
  return ago(Math.floor(diffHr / 24), 'day');
}

export function detectComposerTrigger(text: string): ComposerTrigger | null {
  if (!text) return null;
  const trimmedStart = text.trimStart();
  if (trimmedStart.startsWith('/') && !trimmedStart.includes(' ')) {
    const startIndex = text.indexOf('/');
    return {
      kind: '/',
      query: trimmedStart.slice(1).toLowerCase(),
      startIndex,
    };
  }
  // After other words only a skill or a prompt can be called: `look at this /review`.
  const called = text.match(/\s\/([^\s/]*)$/);
  if (called) {
    return { kind: '/', query: called[1].toLowerCase(), startIndex: text.lastIndexOf('/') };
  }
  const match = text.match(/(?:^|\s)@([^\s]*)$/);
  if (match) {
    const atIndex = text.lastIndexOf('@');
    return {
      kind: '@',
      query: (match[1] || '').toLowerCase(),
      startIndex: atIndex,
    };
  }
  return null;
}

export function filterSlashWorkflows(query: string): SlashWorkflowItem[] {
  const q = query.trim().toLowerCase();
  if (!q) return SLASH_WORKFLOWS;
  return SLASH_WORKFLOWS.filter(
    (item) =>
      item.command.toLowerCase().includes(q) ||
      item.title.toLowerCase().includes(q) ||
      item.description.toLowerCase().includes(q),
  );
}

export function filterMentions(
  query: string,
  verticals: EngineeringVertical[],
  clis: HerdrCliProfile[],
  repositories: Repository[],
): MentionItem[] {
  const q = query.trim().toLowerCase();
  const items: MentionItem[] = [
    ...repositories.map((r) => ({
      id: r.id,
      kind: 'repo' as const,
      token: `@${r.fullName}`,
      label: r.fullName,
      meta: `Repository · ${r.provider}`,
    })),
    ...verticals.map((v) => ({
      id: v.id,
      kind: 'vertical' as const,
      token: `@${v.code}-${v.name.split(/\s+/)[0]}`,
      label: `${v.code} · ${v.name}`,
      meta: 'Specialist Vertical Agent',
    })),
    ...clis.map((c) => ({
      id: c.id,
      kind: 'cli' as const,
      token: `@${c.id}`,
      label: c.name,
      meta: c.supportsSessionResume ? 'Herdr CLI · Session Resume' : 'Herdr CLI · Terminal State',
    })),
  ];

  if (!q) return items.slice(0, 10);
  return items
    .filter(
      (item) =>
        item.label.toLowerCase().includes(q) ||
        item.token.toLowerCase().includes(q) ||
        item.meta.toLowerCase().includes(q),
    )
    .slice(0, 10);
}

export function groupPlanStepsByLane(steps: OrchestrationStep[]): ExecutionLaneGroup[] {
  const map = new Map<number, OrchestrationStep[]>();
  for (const step of steps) {
    const lane = typeof step.lane === 'number' ? step.lane : step.order;
    const list = map.get(lane) ?? [];
    list.push(step);
    map.set(lane, list);
  }
  return Array.from(map.entries())
    .sort((a, b) => a[0] - b[0])
    .map(([lane, laneSteps]) => ({ lane, steps: laneSteps }));
}

export function buildPlanArtifactSections(
  plan: OrchestrationPlan | null,
  workflow: ClosedLoopWorkflow | null,
  verticalCliBindings: Record<string, string>,
  cliById: Map<string, HerdrCliProfile>,
): PlanArtifactSection[] {
  const sections: PlanArtifactSection[] = [];
  if (workflow) {
    sections.push({
      key: `wf-overview-${workflow.id}`,
      heading: '01. Autonomous Closed-Loop Mandate',
      badge: humanStatus(workflow.currentStage),
      lines: [
        `Objective: ${workflow.title}`,
        `Repository: ${workflow.repositoryFullName}`,
        `Idempotency Key: ${workflow.idempotencyKey}`,
        `Policy Gate Approval: ${workflow.approvalId || 'Not required / cleared'}`,
        `Pull Request State: ${humanStatus(workflow.pullRequestStatus)}`,
      ],
    });
    if (workflow.stageHistory.length > 0) {
      sections.push({
        key: `wf-stages-${workflow.id}`,
        heading: '02. Verified Stage Progression',
        badge: `${workflow.stageHistory.length} stages`,
        lines: workflow.stageHistory.map(
          (st, idx) =>
            `${String(idx + 1).padStart(2, '0')}. [${st.status}] ${humanStatus(st.stage)} (${st.actor}) — ${st.summary}`,
        ),
      });
    }
  }

  if (plan) {
    sections.push({
      key: `plan-objective-${plan.id}`,
      heading: workflow ? '03. Central Brain Orchestration Plan' : '01. Implementation Objective',
      badge: humanStatus(plan.deliveryState || plan.stage),
      lines: [
        `Plan ID: ${plan.id}`,
        `Objective: ${plan.objective}`,
        `Delegated Verticals: ${plan.steps.length} specialist step(s) across parallel DAG lanes`,
      ],
    });

    const lanes = groupPlanStepsByLane(plan.steps);
    for (const laneGroup of lanes) {
      sections.push({
        key: `plan-lane-${plan.id}-${laneGroup.lane}`,
        heading: `Lane ${laneGroup.lane} · Parallel Execution Track`,
        badge: `${laneGroup.steps.length} agent${laneGroup.steps.length === 1 ? '' : 's'}`,
        lines: laneGroup.steps.map((s) => {
          const cliId = verticalCliBindings[s.verticalId] || 'claude-code';
          const cliName = cliById.get(cliId)?.name || cliId;
          const deps = s.dependsOnStepIds.length > 0 ? ` (after ${s.dependsOnStepIds.join(', ')})` : '';
          return `[${s.verticalId} -> ${cliName}] ${s.title} · risk=${s.riskLevel || 'low'}${deps}`;
        }),
      });
    }
  }

  return sections;
}

export function starterPromptsForVertical(
  vertical?: EngineeringVertical,
  project?: Project | null,
  repo?: Repository | null,
): Array<{ label: string; prompt: string }> {
  const name = vertical?.name || 'Engineering';
  const code = vertical?.code || 'V02';
  const target = repo?.fullName || project?.name || 'the active workspace';
  if (code === 'V04' || name.toLowerCase().includes('security')) {
    return [
      {
        label: 'Security & RBAC Audit',
        prompt: `Audit authentication guards, RBAC boundaries, and path safety across ${target}.`,
      },
      {
        label: 'Secret & Injection Scan',
        prompt: `Inspect API routes and command runners in ${target} for input validation and secret redaction gaps.`,
      },
      {
        label: 'Dependency & Policy Check',
        prompt: `Review dependencies and protected approval gates in ${target} and list concrete fixes.`,
      },
    ];
  }
  if (code === 'V03' || name.toLowerCase().includes('frontend')) {
    return [
      {
        label: 'UI & Responsive Audit',
        prompt: `Inspect layout responsiveness, keyboard navigation, and contrast in ${target}.`,
      },
      {
        label: 'State & Error Boundaries',
        prompt: `Check loading, empty, and error states across views in ${target} and propose targeted improvements.`,
      },
      {
        label: 'Design System Polish',
        prompt: `Audit light/dark theme tokens and visual hierarchy in ${target} for consistency.`,
      },
    ];
  }
  return [
    {
      label: `Analyze & Plan (${code})`,
      prompt: `Inspect ${target} as ${code} ${name}, map the architecture, and propose a concrete implementation plan.`,
    },
    {
      label: 'Inspect Recent Changes',
      prompt: `Check git status and recent diffs in ${target}, highlight any risks, and suggest next steps.`,
    },
    {
      label: 'Verify Tests & Build',
      prompt: `Inspect the test suite and build pipeline in ${target} and identify any regressions or missing coverage.`,
    },
  ];
}

/**
 * The conversations of the page, and the ones begun elsewhere (`kepler do`, the voice): the server keeps
 * those only as turns, so without this they are in no list.
 */
export function withStreamConversations(
  sessions: BrainSession[],
  streams: ReadonlyArray<{ sessionId: string; lastTurnAt: string; preview: string; title?: string; projectId?: string }>,
): BrainSession[] {
  const known = new Set(sessions.map((session) => session.id));
  const others = streams
    .filter((stream) => !known.has(stream.sessionId))
    .map((stream): BrainSession => ({
      id: stream.sessionId,
      title: stream.title || stream.preview,
      projectId: stream.projectId,
      status: 'active',
      messages: [],
      createdAt: stream.lastTurnAt,
      updatedAt: stream.lastTurnAt,
    }));
  return [...sessions, ...others];
}

export function groupMissionsByWorkspace(
  repositories: Repository[],
  workflows: ClosedLoopWorkflow[],
  plans: OrchestrationPlan[],
  filterQuery = '',
  projects: Project[] = [],
  brainSessions: BrainSession[] = [],
): WorkspaceGroup[] {
  const q = filterQuery.trim().toLowerCase();

  const matchesQuery = (text: string): boolean => !q || text.toLowerCase().includes(q);

  const projectGroups = new Map<string, WorkspaceGroup>(projects.map((project) => [project.id, {
    id: `project:${project.id}`, name: project.name, projectId: project.id, missions: [],
  }]));

  // A project is one group: its folders live inside it. Only a folder without a known project
  // gets a row of its own.
  const groups: WorkspaceGroup[] = [];
  const repoById = new Map<string, WorkspaceGroup>();
  const repoByFullName = new Map<string, WorkspaceGroup>();
  const folderNames = new Map<WorkspaceGroup, string[]>();
  for (const repo of repositories) {
    let group = repo.projectId ? projectGroups.get(repo.projectId) : undefined;
    if (group) {
      group.repositoryId ??= repo.id;
      group.provider ??= repo.provider;
    } else {
      group = {
        id: `repo:${repo.id}`,
        name: repo.fullName,
        repositoryId: repo.id,
        projectId: repo.projectId,
        provider: repo.provider,
        missions: [],
      };
      groups.push(group);
    }
    repoById.set(repo.id, group);
    repoByFullName.set(repo.fullName.toLowerCase(), group);
    folderNames.set(group, [...(folderNames.get(group) ?? []), repo.fullName]);
  }
  const generalGroup: WorkspaceGroup = {
    id: 'workspace:kepler',
    name: 'Kepler Workspace',
    missions: [],
  };

  for (const wf of workflows) {
    const searchable = `${wf.title} ${wf.repositoryFullName} ${wf.currentStage}`;
    if (!matchesQuery(searchable)) continue;
    const item: WorkspaceMissionItem = {
      id: wf.id,
      kind: 'workflow',
      title: wf.title,
      status: wf.currentStage,
      subtitle: `${wf.stageHistory.length} ${wf.stageHistory.length === 1 ? 'step' : 'steps'}`,
      timestamp: wf.updatedAt || wf.createdAt,
      repositoryId: wf.repositoryId,
    };
    const target =
      (wf.repositoryId ? repoById.get(wf.repositoryId) : undefined) ??
      repoByFullName.get(wf.repositoryFullName.toLowerCase()) ??
      generalGroup;
    target.missions.push(item);
  }

  for (const p of plans) {
    const searchable = `${p.objective} ${p.id} ${p.stage}`;
    if (!matchesQuery(searchable)) continue;
    const item: WorkspaceMissionItem = {
      id: p.id,
      kind: 'plan',
      title: p.objective,
      status: p.stage,
      subtitle: `${p.steps.length} verticals`,
      timestamp: p.updatedAt || p.createdAt,
    };
    const matchingRepo = p.projectId
      ? repositories.find((r) => r.projectId === p.projectId)
      : undefined;
    const projectGroup = p.projectId ? projectGroups.get(p.projectId) : undefined;
    const target = projectGroup ?? (matchingRepo ? repoById.get(matchingRepo.id) : undefined) ?? generalGroup;
    target.missions.push(item);
  }

  const planSessionIds = new Set(plans.map((p) => p.sessionId).filter(Boolean));
  for (const session of brainSessions) {
    if (planSessionIds.has(session.id)) continue;
    const searchable = `${session.title} ${session.id}`;
    if (!matchesQuery(searchable)) continue;
    const msgCount = session.messages.length;
    const item: WorkspaceMissionItem = {
      id: session.id,
      kind: 'chat',
      title: session.title || 'Agent conversation',
      status: msgCount > 0 ? 'active' : 'idle',
      subtitle: msgCount > 0 ? `${Math.ceil(msgCount / 2)} turn${msgCount > 2 ? 's' : ''}` : 'Chat thread',
      timestamp: session.updatedAt || session.createdAt,
    };
    const projectGroup = session.projectId ? projectGroups.get(session.projectId) : undefined;
    const matchingRepo = session.projectId
      ? repositories.find((r) => r.projectId === session.projectId)
      : undefined;
    const target = projectGroup ?? (matchingRepo ? repoById.get(matchingRepo.id) : undefined) ?? generalGroup;
    target.missions.push(item);
  }

  groups.unshift(...projectGroups.values());
  for (const g of [...groups, generalGroup]) {
    g.missions.sort((a, b) => Date.parse(b.timestamp || '0') - Date.parse(a.timestamp || '0'));
  }

  const visibleRepos = groups.filter(
    (g) => !q || matchesQuery(g.name) || (folderNames.get(g) ?? []).some(matchesQuery) || g.missions.length > 0,
  );
  if (generalGroup.missions.length > 0 || visibleRepos.length === 0) {
    return [...visibleRepos, generalGroup];
  }
  return visibleRepos;
}

export function buildEvidenceLogLines(sessions: HerdrSession[]): Array<{ paneId: string; cliName: string; summary: string; lines: string[] }> {
  return sessions.map((s) => ({
    paneId: s.paneId,
    cliName: s.cliName,
    summary: s.structuredEvidence?.summary || `State: ${humanStatus(s.state)} · ${s.terminalBuffer.length} buffered lines`,
    lines: s.terminalBuffer.slice(-8).map((l) => `[${l.stream}] ${l.text}`),
  }));
}
