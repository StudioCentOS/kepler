import { keepWhatPeopleWrote } from '../i18n/language';
import type { Lesson } from '../../../shared/lessons';
import type { PushDevice, PushPreferences } from '../../../shared/push';
import type { CatalogAgent, CatalogEntry } from '../../../shared/agentCatalog';
import type { SwarmTask } from './swarmScene';
import type { TeamSwarmResponse } from './teamSwarm';
import type { BrainNoteRecord, BrainNoteScope, BrainNotesView } from '../../../shared/brainNotes';
import type { Roadmap, RoadmapRow } from '../../../shared/roadmap';
import type { AgentTerminal, TerminalMachine, TerminalQuestion } from '../../../shared/terminals';
import type { ChatPlan } from '../../../shared/chatPlans';
import type { LibraryDocument, LibraryEntry, LibraryKind, SkillTrialCase } from '../../../shared/library';
import type { AwayReport, Routine } from '../../../shared/routines';
import { INITIAL_REALTIME_STATUS, reduceRealtime, type RealtimeStatus } from './realtimeStatus';
import { completeBrowserAuth } from './desktopAuth';
import type { N8nDraft, WorkflowSummary, WorkflowGraph, WorkflowNodeSpec, WorkflowRun } from "../../../shared/workflows";
import type { DockerContainer, GitHubWorkspace, McpRegistryEntry, OpenVsxExtension, WorkspaceUpdateInfo } from '../../../shared/workspaceTools';
import type { SwarmBoardSummary, SwarmBoardView } from '../../../shared/swarmBoard';
import type { TeamProposal } from './teamBuild';
import type { RunStreamEvent } from '../../../shared/runActivity';
import type {
  ChromeDevToolsMcpStatus,
  CuratedMcpCatalogItem,
  CuratedPluginCatalogItem,
  InstalledMcpServer,
  InstalledPlugin,
  JsonHookEvent,
  KeplerJsonHook,
  LiveBrowserInspectResult,
  LiveMarketplaceItem,
  OfficialMarketSource,
  RepoStudyReportRecord,
  SwarmBoardMessage,
  SwarmSubagentProgress,
} from '../../../shared/storeCatalog';
import type {
  HandoffMessage,
  Agent,
  AgentRegistration,
  AgentRun,
  AgentSkill,
  Approval,
  ArtifactComment,
  AuditEvent,
  AuditVerifyResult,
  AuthStatus,
  AutonomousMandate,
  BrainResponsibility,
  BrainSession,
  BrowserLevel,
  BrowserPluginState,
  BudgetLimit,
  CapabilityActivationSnapshot,
  CapabilityRegistryEntry,
  ClosedLoopWorkflow,
  CodeFile,
  CodeMap,
  CloudCosts,
  CloudCredentialSummary,
  CloudDeployJob,
  CloudGcpInstance,
  CloudGcpInstancesResponse,
  CloudMachineChange,
  CloudMachineOptions,
  CloudMachinePrice,
  CloudMachineSpec,
  CloudOvhConfig,
  CloudOvhStatus,
  CloudServersResponse,
  CloudResource,
  CollaborationArtifact,
  CollaborationArtifactKind,
  ContinuousEngineeringReport,
  DaemonRuntimeState,
  DecisionChallenge,
  EngineeringVertical,
  EvidenceKind,
  EvidenceReference,
  ExecutionWorkspace,
  GovernanceDecision,
  GovernancePolicy,
  GcpProjectsResponse,
  GoogleSignInConfig,
  HerdrCliProfile,
  HerdrControlKey,
  HerdrDiffSummary,
  HerdrMachine,
  HerdrReconcileResult,
  HerdrRoutingRecommendation,
  HerdrRuntimeStatus,
  HerdrSession,
  HerdrStructuredEvidence,
  Incident,
  IntegrationId,
  IntegrationPublic,
  KnowledgeDocument,
  MandateAutonomyMode,
  MandateCheckScope,
  MemoryEntry,
  ModelBenchmarkRun,
  ModelComparisonReport,
  ModelRole,
  ModelRoute,
  ModelRouteResolution,
  OrchestrationMode,
  OrchestrationPlan,
  Organization,
  PortfolioReadinessReport,
  PortfolioSignal,
  Project,
  ProjectCheck,
  ProjectContextBundle,
  Repository,
  ReviewReport,
  RiskLevel,
  Role,
  SchedulerConfig,
  Goal,
  Task,
  TaskPriority,
  Team,
  TeamInvite,
  TeamNotification,
  TeamAssignableAgent,
  TeamView,
  TelemetrySpan,
  UserPublic,
  ChatOptions,
} from '../../../shared/commandCenter';

// The session Bearer token is held in memory and never written to localStorage/sessionStorage. The
// desktop app also hands it to the main process, which keeps it in the system keyring so a restart
// does not sign the person out (`sessionVault`); the browser keeps its own HttpOnly cookie instead.
let memoryToken: string | null = null;

export interface BoardPeer {
  id: string;
  name: string;
  page: string;
  x: number | null;
  y: number | null;
}

/**
 * Sets the page's session. The desktop app also keeps it in the system keyring: saved on sign-in and
 * removed on sign-out. `saved: 'leave'` changes the page only: the sidecar session of a local server is
 * minted again at every launch and must not be kept, and a 401 in the middle of the page proves little
 * about the saved copy, which the next launch checks with the server.
 */
export function setSessionToken(token: string | null, saved: 'update' | 'leave' = 'update'): void {
  memoryToken = token;
  const vault = window.kepler?.sessionVault;
  if (!vault || saved === 'leave') return;
  void (token ? vault.save(token) : vault.clear()).catch(() => undefined);
}

export function getSessionToken(): string | null {
  return memoryToken;
}

/** The one place the page fetches bytes with the session (see `keptPicture.ts`). */
export const fetchWithSession = (path: string): Promise<Response | null> =>
  fetch(path, { headers: memoryToken ? { 'X-Kepler-Client': '1', Authorization: `Bearer ${memoryToken}` } : { 'X-Kepler-Client': '1' }, credentials: 'same-origin' }).catch(() => null);

/** An agent at work, or in line for one of the places of this machine. */
export interface AgentPlace {
  kind: 'chat' | 'worker' | 'review' | 'session' | 'terminal';
  label: string;
  projectId?: string;
  /** The conversation or the terminal it belongs to. */
  reference?: string;
  since: string;
}
/** Something an answer in chat proposed, or a lead asked, that waits for a person. */
export interface PendingAction {
  turnId: string;
  index: number;
  title: string;
  detail: string;
  projectId?: string | null;
  conversationId?: string | null;
  createdAt: string;
}

export interface AgentPlacesView { limit: number; busy: number; working: AgentPlace[]; waiting: AgentPlace[] }

export interface WebPtySession { id: string; cwdLabel: string; projectId?: string; running: boolean; program?: string; createdAt: string }

export class ApiError extends Error {
  readonly status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

/**
 * The server answers errors in three shapes: `{ "error": "text" }` (Node era routes),
 * `{ "code", "message" }` (sign-in and the Rust handlers) and `{ "error": { "message" } }` (billing).
 * Reading only the first one showed "Request failed (HTTP 401)" for a wrong password.
 */
export function errorMessage(body: unknown): string | null {
  if (!body || typeof body !== 'object') return null;
  const { error, message } = body as { error?: unknown; message?: unknown };
  if (typeof message === 'string' && message.trim()) return message;
  if (typeof error === 'string' && error.trim()) return error;
  if (error && typeof error === 'object') {
    const nested = (error as { message?: unknown }).message;
    if (typeof nested === 'string' && nested.trim()) return nested;
  }
  return null;
}

async function request<T>(path: string, init: RequestInit = {}): Promise<T> {
  const headers = new Headers(init.headers);
  headers.set('X-Kepler-Client', '1');
  if (init.body && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }
  if (memoryToken) {
    headers.set('Authorization', `Bearer ${memoryToken}`);
  }
  const desktop = window.kepler?.requestCommandCenter;
  let status: number;
  let text: string;
  if (desktop) {
    if (init.body != null && typeof init.body !== 'string') throw new Error('Expected a JSON request body');
    ({ status, text } = await desktop({
      path,
      method: init.method ?? 'GET',
      authorization: headers.get('Authorization'),
      body: init.body ?? undefined,
    }));
  } else {
    const response = await fetch(`/api/v1${path}`, { ...init, headers, credentials: 'same-origin' });
    status = response.status;
    text = await response.text();
  }
  let parsed: unknown = null;
  if (text) {
    try {
      parsed = JSON.parse(text);
    } catch {
      parsed = null;
    }
  }
  if (status < 200 || status >= 300) {
    throw new ApiError(status, errorMessage(parsed) ?? `Request failed (HTTP ${status})`);
  }
  keepWhatPeopleWrote(parsed);
  return parsed as T;
}

/**
 * Restores the initial workspace auth state. A desktop app on a loopback control plane opens the
 * sidecar session; against a remote control plane that route is absent (403/404), so the app falls
 * through to the normal login screen instead of showing a connection error.
 */
export async function loadInitialWorkspaceSession(desktop: boolean): Promise<{
  user: UserPublic | null;
  authStatus: AuthStatus;
}> {
  let user: UserPublic | null = null;
  if (desktop) {
    try {
      const session = await api.openDesktopWorkspace();
      setSessionToken(session.token, 'leave');
      user = session.user;
    } catch (err) {
      if (!(err instanceof ApiError) || ![401, 403, 404].includes(err.status)) throw err;
    }
    if (!user) user = await restoreSavedSession();
  } else {
    const exchanged = await completeBrowserAuth();
    if (exchanged) user = exchanged.user;
    if (!user) {
      try {
        // The session cookie is HttpOnly, so the page cannot read it; the server turns it back into
        // the session after a reload. Without a cookie this is a 401 and the login view renders.
        const session = await api.restoreSession();
        setSessionToken(session.token);
        user = session.user;
      } catch {
        // No session cookie, or it expired.
      }
    }
  }
  const authStatus = await api.getAuthStatus();
  return { user, authStatus };
}

/**
 * The desktop app has no cookie, so a launch picks up the session the main process saved. Only the
 * server saying the session is over (401/403) throws it away; an unreachable server leaves it for the
 * next try, and the caller shows the connection error instead of the sign-in screen.
 */
async function restoreSavedSession(): Promise<UserPublic | null> {
  const vault = window.kepler?.sessionVault;
  if (!vault) return null;
  let saved: string | null = null;
  try {
    saved = await vault.load();
  } catch {
    return null;
  }
  if (!saved) return null;
  memoryToken = saved;
  try {
    const session = await api.restoreSession();
    setSessionToken(session.token);
    return session.user;
  } catch (err) {
    memoryToken = null;
    // Only a 401 from the server's own session route says the session is over; a 403 can come from a
    // proxy or a captive portal on the way.
    if (err instanceof ApiError && err.status === 401) {
      await vault.clear().catch(() => undefined);
      return null;
    }
    if (err instanceof ApiError && err.status === 403) return null;
    throw err;
  }
}

function textField(body: Record<string, unknown>, key: string): string | undefined {
  const value = body[key];
  return typeof value === 'string' ? value : undefined;
}

function stringListField(body: Record<string, unknown>, key: string): string[] | undefined {
  const value = body[key];
  if (!Array.isArray(value)) return undefined;
  return value.filter((item): item is string => typeof item === 'string');
}

function numberField(body: Record<string, unknown>, key: string): number | undefined {
  const value = body[key];
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined;
}

function providerRuntime(provider: string): { runtime: string; command: string } {
  switch (provider) {
    case 'claude_code':
      return { runtime: 'claude_code', command: 'claude' };
    case 'codex':
      return { runtime: 'codex', command: 'codex' };
    case 'herdr':
      return { runtime: 'opencode', command: 'opencode' };
    default:
      return { runtime: 'generic_cli', command: provider || 'openhands' };
  }
}

function canonicalCreateBody(body: Record<string, unknown>): Record<string, unknown> {
  const provider = textField(body, 'provider') ?? 'openhands';
  const { runtime, command } = providerRuntime(provider);
  const assignedProjectId = textField(body, 'assignedProjectId') || null;
  const supportedTools = stringListField(body, 'supportedTools');
  const capabilities = stringListField(body, 'capabilities');
  const tools = supportedTools && supportedTools.length > 0 ? supportedTools : capabilities ?? [];
  const projectPermissions = stringListField(body, 'projectPermissions')
    ?? (assignedProjectId ? [assignedProjectId] : []);
  const payload: Record<string, unknown> = {
    name: textField(body, 'name') ?? '',
    runtime,
    command,
    system_prompt: textField(body, 'systemPrompt') ?? '',
    model: textField(body, 'model') || null,
    enabled: typeof body.enabled === 'boolean' ? body.enabled : true,
    allowed_tools: tools,
    project_id: assignedProjectId,
    assigned_vertical_ids: stringListField(body, 'assignedVerticalIds') ?? [],
    assigned_skill_slugs: stringListField(body, 'assignedSkillSlugs') ?? [],
    assigned_mcp_server_ids: stringListField(body, 'assignedMcpServerIds') ?? [],
    assigned_plugin_ids: stringListField(body, 'assignedPluginIds') ?? [],
    preferred_cli_id: textField(body, 'preferredCliId') || null,
    project_permissions: projectPermissions,
  };
  const slug = textField(body, 'slug');
  if (slug) payload.slug = slug;
  const maxRuns = numberField(body, 'maxConcurrentRuns');
  if (maxRuns !== undefined) payload.max_concurrent_runs = maxRuns;
  const maxCost = numberField(body, 'maxCostPerRunUsd');
  if (maxCost !== undefined) payload.max_cost_per_run_usd = maxCost;
  return payload;
}

function canonicalUpdateBody(body: Record<string, unknown>): Record<string, unknown> {
  const payload: Record<string, unknown> = {};
  const name = textField(body, 'name');
  if (name !== undefined) payload.name = name;
  const model = textField(body, 'model');
  if (model !== undefined) payload.model = model;
  const prompt = textField(body, 'systemPrompt');
  if (prompt !== undefined) payload.system_prompt = prompt;
  if ('supportedTools' in body) {
    payload.allowed_tools = stringListField(body, 'supportedTools') ?? [];
  } else if ('capabilities' in body) {
    payload.allowed_tools = stringListField(body, 'capabilities') ?? [];
  }
  for (const [camel, snake] of [
    ['assignedVerticalIds', 'assigned_vertical_ids'],
    ['assignedSkillSlugs', 'assigned_skill_slugs'],
    ['assignedMcpServerIds', 'assigned_mcp_server_ids'],
    ['assignedPluginIds', 'assigned_plugin_ids'],
  ] as const) {
    if (camel in body) payload[snake] = stringListField(body, camel) ?? [];
  }
  if ('preferredCliId' in body) {
    payload.preferred_cli_id = textField(body, 'preferredCliId') || null;
  }
  const maxRuns = numberField(body, 'maxConcurrentRuns');
  if (maxRuns !== undefined) payload.max_concurrent_runs = maxRuns;
  const maxCost = numberField(body, 'maxCostPerRunUsd');
  if (maxCost !== undefined) payload.max_cost_per_run_usd = maxCost;
  if ('projectPermissions' in body) {
    const permissions = stringListField(body, 'projectPermissions') ?? [];
    payload.project_permissions = permissions;
    if (!('assignedProjectId' in body)) payload.project_id = permissions[0] ?? null;
  }
  if ('assignedProjectId' in body) {
    payload.project_id = textField(body, 'assignedProjectId') || null;
  }
  if (typeof body.enabled === 'boolean') payload.enabled = body.enabled;
  return payload;
}

function runtimeProvider(runtime: string): Agent['provider'] {
  switch (runtime) {
    case 'claude_code':
      return 'claude_code';
    case 'codex':
      return 'codex';
    case 'opencode':
      return 'herdr';
    default:
      return 'openhands';
  }
}

function registrationToAgent(record: AgentRegistration): Agent {
  const provider = runtimeProvider(record.runtime);
  const type: Agent['type'] = record.slug === 'orchestrator'
    ? 'orchestrator'
    : record.runtime.toLowerCase().includes('mcp')
      ? 'mcp'
      : 'coding';
  const adapterStatus: Agent['adapterStatus'] = provider === 'claude_code' || provider === 'codex'
    ? 'not_implemented'
    : 'unconfigured';
  const availability: Agent['availability'] = provider === 'claude_code' || provider === 'codex'
    ? 'not_implemented'
    : record.slug === 'orchestrator'
      ? 'available'
      : 'offline';
  const assignedVerticalIds = record.assigned_vertical_ids.length > 0
    ? record.assigned_vertical_ids
    : record.slug && /^v\d{2}-/.test(record.slug)
      ? [record.slug]
      : [];
  const projectPermissions = record.project_permissions.length > 0
    ? record.project_permissions
    : record.project_id
      ? [record.project_id]
      : [];
  return {
    id: record.id,
    name: record.name,
    type,
    provider,
    adapterStatus,
    model: record.model ?? 'unspecified',
    capabilities: record.allowed_tools,
    supportedTools: record.allowed_tools,
    assignedVerticalIds,
    assignedSkillSlugs: record.assigned_skill_slugs,
    assignedMcpServerIds: record.assigned_mcp_server_ids,
    assignedPluginIds: record.assigned_plugin_ids,
    ...(record.preferred_cli_id ? { preferredCliId: record.preferred_cli_id } : {}),
    maxConcurrentRuns: record.max_concurrent_runs,
    maxCostPerRunUsd: record.max_cost_per_run_usd,
    ...(record.system_prompt ? { systemPrompt: record.system_prompt } : {}),
    projectPermissions,
    repositoryPermissions: [],
    availability,
    status: availability === 'available' ? 'idle' : 'offline',
    ...(record.project_id ? { assignedProjectId: record.project_id } : {}),
    totalCostUsd: 0,
    totalRuns: 0,
    usage: { totalTokens: 0, totalInputTokens: 0, totalOutputTokens: 0 },
    createdAt: record.created_at,
    updatedAt: record.updated_at,
  };
}

export interface DefectSource {
  address: string;
  /** The name of the variable. The key is never sent. */
  keyVariable: string;
  keySet: boolean;
  enabled: boolean;
  launchesPerDay: number;
  askedAt: string | null;
  problem: string | null;
}

export interface DefectRecord {
  id: string;
  kind: string;
  subject: string;
  errorCode: string;
  version: string;
  times: number;
  since: string | null;
  state: 'new' | 'person' | 'planning' | 'working' | 'saved' | 'repaired' | 'released' | 'lost' | 'gone';
  reason: string | null;
  runId: string | null;
  commit: string | null;
  updatedAt: string;
}

export interface DefectList {
  source: DefectSource | null;
  defects: DefectRecord[];
}

export const api = {
  listSwarmBoards: () => request<{ root: string; boards: SwarmBoardSummary[] }>('/swarm/boards'),
  swarmBoard: (id: string) => request<{ board: SwarmBoardView }>(`/swarm/boards/${encodeURIComponent(id)}`),
  listWorkflows: () => request<{ nodes: WorkflowNodeSpec[]; workflows: WorkflowSummary[] }>('/workflows'),
  proposeWorkflow: (projectId: string, brief: string) =>
    request<{ proposal: { name: string; graph: WorkflowGraph; intervalMinutes?: number; testAvailable: boolean } }>(
      '/workflows/propose', { method: 'POST', body: JSON.stringify({ projectId, brief }) },
    ),
  listN8nBindings: (projectId: string) => request<{ bindings: { key: string; label?: string; testAvailable: boolean }[]; authoring: boolean; generation: boolean; drafts: N8nDraft[] }>(
    `/workflows/n8n/${encodeURIComponent(projectId)}`,
  ),
  createN8nDraft: (projectId: string, name: string, brief?: string) =>
    request<{ draft: N8nDraft }>(
      `/workflows/n8n/${encodeURIComponent(projectId)}/draft`, { method: 'POST', body: JSON.stringify({ name, brief }) },
    ),
  runN8nDraftSample: (projectId: string, draftId: string, input: string) =>
    request<{ executionId: string }>(`/workflows/n8n/${encodeURIComponent(projectId)}/draft/${draftId}/sample`, {
      method: 'POST', body: JSON.stringify({ input }),
    }),
  verifyN8nDraft: (projectId: string, draftId: string, executionId: string) =>
    request<{ draft: N8nDraft }>(`/workflows/n8n/${encodeURIComponent(projectId)}/draft/${draftId}/test`, {
      method: 'POST', body: JSON.stringify({ executionId }),
    }),
  publishN8nDraft: (projectId: string, draftId: string, versionId: string) =>
    request<{ draft: N8nDraft }>(`/workflows/n8n/${encodeURIComponent(projectId)}/draft/${draftId}/publish`, {
      method: 'POST', body: JSON.stringify({ versionId }),
    }),
  saveWorkflow: (body: { id?: string; projectId: string; revision: number; name: string; graph: WorkflowGraph }) =>
    request<{ workflow: WorkflowSummary }>('/workflows', { method: 'PUT', body: JSON.stringify(body) }),
  validateWorkflow: (body: { projectId: string; graph: WorkflowGraph }) =>
    request<{ nodeCount: number }>('/workflows/validate', { method: 'POST', body: JSON.stringify(body) }),
  publishWorkflow: (id: string, revision: number) => request<{ workflow: WorkflowSummary }>(`/workflows/${id}/publish`, { method: 'POST', body: JSON.stringify({ revision }) }),
  workflowRuns: (id: string) => request<{ runs: WorkflowRun[] }>(`/workflows/${id}/runs`),
  workflowRun: (id: string, runId: string) => request<{ run: WorkflowRun }>(`/workflows/${id}/runs/${runId}`),
  cancelWorkflowRun: (id: string, runId: string) =>
    request<{ run: WorkflowRun }>(`/workflows/${id}/runs/${runId}/cancel`, { method: 'POST' }),
  scheduleWorkflow: (id: string, schedule: { revision: number; intervalMinutes: number; input: string }) =>
    request<{ workflow: WorkflowSummary }>(`/workflows/${id}/schedule`, {
      method: 'PUT', body: JSON.stringify(schedule),
    }),
  unscheduleWorkflow: (id: string) =>
    request<{ workflow: WorkflowSummary }>(`/workflows/${id}/schedule`, { method: 'DELETE' }),
  listMissionWorkflowGrants: (id: string) =>
    request<{ grants: { id: string; missionId: string; paneId: string }[] }>(`/workflows/${id}/mission-grants`),
  grantMissionWorkflow: (id: string, missionId: string) =>
    request<{ grant: { id: string; missionId: string; paneId: string } }>(`/workflows/${id}/mission-grants`, {
      method: 'POST', body: JSON.stringify({ missionId }),
    }),
  revokeMissionWorkflow: (id: string, grantId: string) =>
    request<{ ok: boolean }>(`/workflows/${id}/mission-grants/${grantId}`, { method: 'DELETE' }),
  deliverWorkflowRun: (id: string, runId: string) =>
    request<{ run: WorkflowRun }>(`/workflows/${id}/runs/${runId}/deliver`, { method: 'POST' }),
  retryWorkflowRun: (id: string, previousId: string, runId: string, resume: boolean) =>
    request<{ run: WorkflowRun }>(`/workflows/${id}/runs/${previousId}/retry`, {
      method: 'POST', body: JSON.stringify({ runId, resume }),
    }),
  runWorkflow: (id: string, body: { revision: number; mode: 'test' | 'published'; input: string; runId: string; missionSessionId?: string }) =>
    request<{ run: WorkflowRun }>(`/workflows/${id}/runs`, { method: 'POST', body: JSON.stringify(body) }),
  openDesktopWorkspace: () => request<{ token: string; user: UserPublic }>('/desktop/session', { method: 'POST' }),
  searchMcpRegistry: (search: string) => request<{ entries: McpRegistryEntry[] }>(
    `/desktop/tools/mcp-registry?search=${encodeURIComponent(search)}`,
  ),
  searchOpenVsx: (query: string) => request<{ entries: OpenVsxExtension[] }>(`/desktop/tools/open-vsx?search=${encodeURIComponent(query)}`),
  checkWorkspaceUpdate: () => request<WorkspaceUpdateInfo>('/desktop/tools/updates'),
  getWorkspaceGitHub: (repo: string) => request<GitHubWorkspace>(`/desktop/tools/github?repo=${encodeURIComponent(repo)}`),
  getDockerContainers: () => request<{ containers: DockerContainer[] }>('/desktop/tools/docker'),
  getDockerLogs: (id: string) => request<{ logs: string }>(`/desktop/tools/docker/${encodeURIComponent(id)}/logs`),
  setDockerContainerState: (id: string, action: 'start' | 'stop') =>
    request<void>(`/desktop/tools/docker/${encodeURIComponent(id)}/${action}`, { method: 'POST' }),
  getAuthStatus: () => request<AuthStatus>('/auth/status'),
  getCloudOvhStatus: () => request<CloudOvhStatus>('/cloud/ovh/status'),
  getCloudOvhConfig: () => request<CloudOvhConfig>('/cloud/ovh/config'),
  getCloudServers: () => request<CloudServersResponse>('/cloud/servers'),
  restartServerService: (server: string, service: string) =>
    request<{ running: boolean | null; accepted: boolean }>(`/cloud/servers/${encodeURIComponent(server)}/restart`, { method: 'POST', body: JSON.stringify({ service }) }),
  backupServer: (server: string) => request<{ accepted: boolean }>(`/cloud/servers/${encodeURIComponent(server)}/backup`, { method: 'POST' }),
  getCloudCosts: () => request<CloudCosts>('/cloud/costs'),
  setServerPrice: (name: string, monthlyCents: number, currency: string) =>
    request<CloudCosts>(`/cloud/costs/servers/${encodeURIComponent(name)}`, { method: 'PUT', body: JSON.stringify({ monthly_cents: monthlyCents, currency }) }),
  removeServerPrice: (name: string) => request<CloudCosts>(`/cloud/costs/servers/${encodeURIComponent(name)}`, { method: 'DELETE' }),
  connectBillingExport: (exportTable: string) => request<CloudCosts>('/cloud/costs/google', { method: 'PUT', body: JSON.stringify({ export_table: exportTable }) }),
  disconnectBillingExport: () => request<CloudCosts>('/cloud/costs/google', { method: 'DELETE' }),
  getCloudResources: () => request<{ resources: CloudResource[] }>('/cloud/resources'),
  getCloudCredentials: () => request<CloudCredentialSummary[]>('/cloud/credentials'),
  getCloudGcpProjects: () => request<GcpProjectsResponse>('/cloud/gcp/projects'),
  getCloudGcpInstances: () => request<CloudGcpInstancesResponse>('/cloud/gcp/instances'),
  getCloudDeployJobs: () => request<{ jobs: CloudDeployJob[] }>('/cloud/deploys/jobs'),
  addCloudCredential: (body: { provider: 'gcp'; name: string; secret: string }) =>
    request<CloudCredentialSummary>('/cloud/credentials', { method: 'POST', body: JSON.stringify(body) }),
  removeCloudCredential: (id: string) => request<unknown>(`/cloud/credentials/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  getMachineOptions: (place: { project?: string; zone?: string }) =>
    request<CloudMachineOptions>(`/cloud/gcp/options?${new URLSearchParams(Object.entries(place).filter(([, value]) => value))}`),
  priceMachine: (spec: CloudMachineSpec) => request<CloudMachinePrice>('/cloud/gcp/price', { method: 'POST', body: JSON.stringify(spec) }),
  createMachine: (spec: CloudMachineSpec, acceptedHourly: number) =>
    request<CloudMachineChange>('/cloud/gcp/machines', { method: 'POST', body: JSON.stringify({ ...spec, accepted_hourly: acceptedHourly }) }),
  changeMachine: ({ name, project, zone }: CloudGcpInstance, action: 'start' | 'stop') =>
    request<CloudMachineChange>(`/cloud/gcp/machines/${encodeURIComponent(name)}/${action}?${new URLSearchParams({ project, zone })}`, { method: 'POST' }),
  deleteMachine: ({ name, project, zone }: CloudGcpInstance, confirm: string) =>
    request<CloudMachineChange>(`/cloud/gcp/machines/${encodeURIComponent(name)}?${new URLSearchParams({ project, zone, confirm })}`, { method: 'DELETE' }),
  getGoogleConfig: () => request<GoogleSignInConfig>('/auth/google/config'),
  googleSignIn: (idToken: string) =>
    request<{ token: string; user: UserPublic }>('/auth/google', {
      method: 'POST',
      body: JSON.stringify({ idToken }),
    }),
  exchangeOidcLogin: (code: string) =>
    request<{ token: string; user: UserPublic }>('/auth/oidc/exchange', {
      method: 'POST',
      body: JSON.stringify({ code }),
    }),
  oidcLoginUrl: (provider: 'github' | 'google' | 'okta') =>
    `/api/v1/auth/oidc/login/${provider}?return_to=${encodeURIComponent('/app/')}`,
  registerAccount: (body: { email: string; password: string }) =>
    request<{ token: string; expiresAt: number; user: UserPublic }>('/auth/register', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  claimWorkspace: (body: { email: string; name: string; password: string; organizationName?: string }) =>
    request<{ token: string; expiresAt: number; user: UserPublic }>('/auth/claim', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  login: (body: { email: string; password: string }) =>
    request<{ token: string; expiresAt: number; user: UserPublic }>('/auth/login', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  logout: () => request<{ ok: boolean }>('/auth/logout', { method: 'POST' }),
  exportAccount: () => request<Record<string, unknown>>('/account/export'),
  deleteAccount: (email: string) =>
    request<{ workspacesDeleted: number; workspacesKept: number }>('/account', {
      method: 'DELETE',
      body: JSON.stringify({ email }),
    }),
  /** Asks who the session cookie signs in, so a reloaded page carries on instead of asking for a password. */
  restoreSession: () => request<{ token: string; user: UserPublic }>('/auth/session', { method: 'POST' }),
  getMe: () => request<{ user: UserPublic; organization: Organization; teams: Team[] }>('/auth/me'),
  startOidcLogin: (provider: 'github' | 'google' | 'okta') =>
    request<{ ok: boolean; provider: string; authorizationUrl: string; state: string }>(`/auth/oidc/start/${provider}`),
  listTeamInvites: () => request<{ invites: TeamInvite[] }>('/auth/invites'),
  createTeamInvite: (body: { email: string; role: Role; ttlHours?: number }) =>
    request<{ invite: TeamInvite; inviteToken: string }>('/auth/invites', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  revokeTeamInvite: (id: string) =>
    request<{ ok: boolean }>(`/auth/invites/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  acceptTeamInvite: (body: { token: string; name: string; password: string }) =>
    request<{ token: string; expiresAt: number; user: UserPublic }>('/auth/accept-invite', {
      method: 'POST',
      body: JSON.stringify({ inviteToken: body.token, name: body.name, password: body.password }),
    }),
  exportGovernanceBackup: () =>
    request<{ exportedAt: string; schemaVersion: number; redactedSecrets: true; snapshot: Record<string, unknown> }>(
      '/governance/backup',
      { method: 'POST' },
    ),

  getProjects: () => request<{ projects: Project[] }>('/projects'),
  getBrainNotes: (projectId: string, trash = false) =>
    request<BrainNotesView>(`/projects/${encodeURIComponent(projectId)}/brain-notes${trash ? '?trash=true' : ''}`),
  /** Deletes notes, or puts them back: they can come back for 30 days. */
  trashBrainNotes: (projectId: string, ids: string[], restore = false) =>
    request<{ notes: BrainNoteRecord[]; refused: number }>(`/projects/${encodeURIComponent(projectId)}/brain-notes/trash`, { method: 'POST', body: JSON.stringify({ ids, restore }) }),
  createBrainNote: (projectId: string, body: { scope: BrainNoteScope; agentId?: string; kind: string; title: string; content: string }) =>
    request<{ note: BrainNoteRecord }>(`/projects/${encodeURIComponent(projectId)}/brain-notes`, { method: 'POST', body: JSON.stringify(body) }),
  updateBrainNote: (projectId: string, noteId: string, body: { title?: string; content?: string; status?: string; tags?: string[] }) =>
    request<{ note: BrainNoteRecord }>(`/projects/${encodeURIComponent(projectId)}/brain-notes/${encodeURIComponent(noteId)}`, { method: 'PATCH', body: JSON.stringify(body) }),
  promoteBrainNote: (projectId: string, noteId: string, body: { targetScope: BrainNoteScope; agentId?: string }) =>
    request<{ note: BrainNoteRecord }>(`/projects/${encodeURIComponent(projectId)}/brain-notes/${encodeURIComponent(noteId)}/promote`, { method: 'POST', body: JSON.stringify(body) }),
  /** `since` is the version already held: the content then comes back as null. */
  getBoard: (projectId: string, since?: number) =>
    request<{ content: unknown; version: number }>(`/projects/${encodeURIComponent(projectId)}/board${since ? `?since=${since}` : ''}`),
  saveBoard: (projectId: string, board: { content: unknown; version: number }) =>
    request<{ version: number }>(`/projects/${encodeURIComponent(projectId)}/board`, { method: 'PUT', body: JSON.stringify(board) }),
  /** What the chat menus may offer: models, agents and subscription use. */
  chatOptions: () => request<ChatOptions>('/orchestrator/options'),
  pushConfig: () => request<{ publicKey: string }>('/push/config'),
  pushDevices: () => request<{ subscriptions: PushDevice[] }>('/push/subscriptions'),
  addPushDevice: (device: PushSubscriptionJSON & { userAgent: string }) => request<unknown>('/push/subscriptions', { method: 'POST', body: JSON.stringify(device) }),
  removePushDevice: (id: string) => request<unknown>(`/push/subscriptions/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  testPush: () => request<{ sent: number; gone: number; failed: number }>('/push/test', { method: 'POST' }),
  pushPreferences: () => request<{ preferences: PushPreferences }>('/push/preferences'),
  choosePush: (change: Partial<PushPreferences>) => request<{ preferences: PushPreferences }>('/push/preferences', { method: 'PATCH', body: JSON.stringify(change) }),
  boardPresence: (projectId: string, peer: BoardPeer) =>
    request<{ peers: BoardPeer[]; version: number }>(`/projects/${encodeURIComponent(projectId)}/board/presence`, { method: 'POST', body: JSON.stringify(peer) }),
  getOrganisationAgents: () => request<{ agents: TeamAssignableAgent[] }>('/agents'),
  installAgent: (body: { name: string; slug: string; instructions: string }) =>
    request<AgentRegistration>('/agents', {
      method: 'POST',
      body: JSON.stringify({
        name: body.name,
        slug: body.slug,
        system_prompt: body.instructions,
        runtime: 'opencode',
        command: 'opencode',
      }),
    }).then((agent) => ({ id: agent.id })),
  /** What the copy of an agent carries on its project. An empty model leaves the choice to Kepler. */
  equipCopy: (id: string, loadout: { skills: string[]; plugins: string[]; model: string }) =>
    request<AgentRegistration>(`/agents/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify({ assigned_skill_slugs: loadout.skills, assigned_plugin_ids: loadout.plugins, model: loadout.model.trim() }),
    }),
  /** The team Kepler would give a project. Nothing is saved. */
  proposeTeam: (body: { name: string; purpose: string; folder: string }) =>
    request<TeamProposal>('/teams/propose', { method: 'POST', body: JSON.stringify(body) }),
  removeAgent: (agentId: string) => request<{ ok: boolean }>(`/agents/${encodeURIComponent(agentId)}`, { method: 'DELETE' }),
  getProjectTeam: (projectId: string) =>
    request<TeamView>(`/projects/${encodeURIComponent(projectId)}/team`),
  updateProjectTeam: (projectId: string, body: { members: TeamView['members']; note: string }) =>
    request<TeamView>(`/projects/${encodeURIComponent(projectId)}/team`, {
      method: 'PUT',
      body: JSON.stringify(body),
    }),
  projectDefects: (projectId: string) => request<DefectList>(`/projects/${encodeURIComponent(projectId)}/defects`),
  setDefectSource: (projectId: string, body: Pick<DefectSource, 'address' | 'keyVariable' | 'enabled' | 'launchesPerDay'>) =>
    request<DefectSource>(`/projects/${encodeURIComponent(projectId)}/defect-source`, { method: 'PUT', body: JSON.stringify(body) }),
  startDefect: (projectId: string, id: string) =>
    request<void>(`/projects/${encodeURIComponent(projectId)}/defects/${encodeURIComponent(id)}/start`, { method: 'POST' }),
  createProject: (body: { name: string; key?: string; description?: string; environment?: Project['environment'] }) =>
    request<{ project: Project }>('/projects', { method: 'POST', body: JSON.stringify(body) }),
  updateProject: (id: string, body: Partial<Pick<Project, 'name' | 'description' | 'status' | 'environment' | 'workBranch' | 'buildHost'>> & { home?: { machine: string; folder: string } }) =>
    request<{ project: Project }>(`/projects/${encodeURIComponent(id)}`, { method: 'PATCH', body: JSON.stringify(body) }),
  addProjectMember: (projectId: string, userId: string) =>
    request<{ project: Project }>(`/projects/${encodeURIComponent(projectId)}/members`, {
      method: 'POST',
      body: JSON.stringify({ userId }),
    }),
  removeProjectMember: (projectId: string, userId: string) =>
    request<{ project: Project }>(`/projects/${encodeURIComponent(projectId)}/members/${encodeURIComponent(userId)}`, {
      method: 'DELETE',
    }),
  deleteProject: (id: string) =>
    request<{ ok: boolean }>(`/projects/${encodeURIComponent(id)}`, { method: 'DELETE' }),

  getRepositories: () => request<{ repositories: Repository[] }>('/repositories'),
  connectRepository: (body: { fullName: string; projectId: string }) =>
    request<{ repository: Repository }>('/repositories', { method: 'POST', body: JSON.stringify(body) }),
  syncRepository: (id: string) =>
    request<{ repository: Repository }>(`/repositories/${encodeURIComponent(id)}/sync`, { method: 'POST' }),
  disconnectRepository: (id: string) =>
    request<{ ok: boolean }>(`/repositories/${encodeURIComponent(id)}`, { method: 'DELETE' }),

  getTeamSwarmState: () => request<TeamSwarmResponse>('/teamswarm/state'),
  getTasks: () => request<{ tasks: Task[] }>('/tasks'),
  createTask: (body: Record<string, unknown>) =>
    request<{ task: Task }>('/tasks', { method: 'POST', body: JSON.stringify(body) }),
  updateTask: (id: string, body: Record<string, unknown>) =>
    request<{ task: Task }>(`/tasks/${encodeURIComponent(id)}`, { method: 'PATCH', body: JSON.stringify(body) }),
  deleteTask: (id: string) =>
    request<{ ok: boolean }>(`/tasks/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  /** Puts a card under `parentId` (none for the top level), before `beforeId` (none for the end). */
  moveTask: (id: string, place: { parentId?: string; beforeId?: string }) =>
    request<{ task: Task }>(`/tasks/${encodeURIComponent(id)}/move`, { method: 'POST', body: JSON.stringify(place) }),
  roadmap: (today: string) => request<Roadmap>(`/roadmap?${new URLSearchParams({ today })}`),
  tickRequest: (id: string, ticked: boolean) =>
    request<RoadmapRow>(`/roadmap/${encodeURIComponent(id)}/tick`, { method: 'POST', body: JSON.stringify({ ticked }) }),
  getGoals: (projectId: string) =>
    request<{ goals: Goal[] }>(`/goals?projectId=${encodeURIComponent(projectId)}`),
  createGoal: (body: { projectId: string; title: string; description?: string; dueDate?: string }) =>
    request<{ goal: Goal }>('/goals', { method: 'POST', body: JSON.stringify(body) }),
  updateGoal: (id: string, body: Partial<Pick<Goal, 'title' | 'description' | 'status' | 'dueDate'>>) =>
    request<{ goal: Goal }>(`/goals/${encodeURIComponent(id)}`, { method: 'PATCH', body: JSON.stringify(body) }),
  deleteGoal: (id: string) =>
    request<{ ok: boolean }>(`/goals/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  getProjectMessages: (projectId: string) =>
    request<{ messages: HandoffMessage[]; unreadCount: number }>(`/projects/${encodeURIComponent(projectId)}/messages`),
  createProjectMessage: (projectId: string, body: Record<string, unknown>) =>
    request<{ message: HandoffMessage }>(`/projects/${encodeURIComponent(projectId)}/messages`, {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  markProjectMessageRead: (projectId: string, messageId: string) =>
    request<{ message: HandoffMessage }>(
      `/projects/${encodeURIComponent(projectId)}/messages/${encodeURIComponent(messageId)}/read`,
      { method: 'POST' },
    ),

  getRoutines: () => request<{ routines: Routine[] }>('/routines'),
  getAway: (since: string) => request<AwayReport>(`/routines/away?since=${encodeURIComponent(since)}`),
  createRoutine: (body: Record<string, unknown>) =>
    request<{ routine: Routine }>('/routines', { method: 'POST', body: JSON.stringify(body) }),
  updateRoutine: (id: string, body: Record<string, unknown>) =>
    request<{ routine: Routine }>(`/routines/${encodeURIComponent(id)}`, { method: 'PATCH', body: JSON.stringify(body) }),
  deleteRoutine: (id: string) => request<{ ok: boolean }>(`/routines/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  runRoutine: (id: string) => request<{ started: boolean }>(`/routines/${encodeURIComponent(id)}/run`, { method: 'POST' }),
  launchRoutineRun: (id: string, runId: string) =>
    request<unknown>(`/routines/${encodeURIComponent(id)}/runs/${encodeURIComponent(runId)}/launch`, { method: 'POST' }),

  getAgents: () => request<{ agents: AgentRegistration[] }>('/agents')
    .then((result) => ({ agents: result.agents.map(registrationToAgent) })),
  getAgentCatalog: () => request<{ agents: CatalogEntry[] }>('/agent-catalog'),
  getCatalogAgent: (agentId: string) => request<{ agent: CatalogAgent }>(`/agent-catalog/${encodeURIComponent(agentId)}`),
  registerAgent: (body: Record<string, unknown>) =>
    request<AgentRegistration>('/agents', { method: 'POST', body: JSON.stringify(canonicalCreateBody(body)) })
      .then((agent) => ({ agent: registrationToAgent(agent) })),
  updateAgent: (id: string, body: Record<string, unknown>) =>
    request<AgentRegistration>(`/agents/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(canonicalUpdateBody(body)),
    }).then((agent) => ({ agent: registrationToAgent(agent) })),
  deleteAgent: (id: string) =>
    request<{ ok: boolean }>(`/agents/${encodeURIComponent(id)}`, { method: 'DELETE' }),

  getRuns: () => request<{ runs: AgentRun[] }>('/runs'),
  projectTree: (projectId: string) =>
    request<{ runs: { run: { id: string }; agents: { tasks: SwarmTask[] }[] }[] }>(`/projects/${encodeURIComponent(projectId)}/tree`),
  dispatchRun: (body: Record<string, unknown>) =>
    request<{ run: AgentRun }>('/runs', { method: 'POST', body: JSON.stringify(body) }),
  /** What answers in chat proposed and wait for a person, from every project. */
  listPendingActions: () => request<{ actions: PendingAction[] }>('/orchestrator/pending-actions'),
  /** The owner's own answer to a change the Orchestrator proposed: run it (`confirm`) or drop it (`cancel`). */
  confirmChatAction: (turnId: string, index: number, decision: 'confirm' | 'cancel') =>
    request<{ ok: boolean; message: string }>(
      `/orchestrator/turns/${encodeURIComponent(turnId)}/actions/${index}/confirm`,
      { method: 'POST', body: JSON.stringify({ decision }) },
    ),
  /** Says that this window makes the changes an answer asked for, or made them. `first`: no other did before. */
  reportAppChanges: (turnId: string, state: 'taken' | 'done') =>
    request<{ first: boolean }>(`/orchestrator/turns/${encodeURIComponent(turnId)}/app-changes`, { method: 'POST', body: JSON.stringify({ state }) }),
  stopRun: (id: string) =>
    request<{ run: AgentRun }>(`/runs/${encodeURIComponent(id)}/stop`, { method: 'POST' }),

  getApprovals: () => request<{ approvals: Approval[] }>('/approvals'),
  createApproval: (body: Record<string, unknown>) =>
    request<{ approval: Approval }>('/approvals', { method: 'POST', body: JSON.stringify(body) }),
  decideApproval: (id: string, body: { decision: 'approved' | 'rejected'; note?: string }) =>
    request<{ approval: Approval }>(`/approvals/${encodeURIComponent(id)}/decide`, {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  getIncidents: () => request<{ incidents: Incident[] }>('/incidents'),
  createIncident: (body: Record<string, unknown>) =>
    request<{ incident: Incident }>('/incidents', { method: 'POST', body: JSON.stringify(body) }),
  updateIncident: (id: string, body: Record<string, unknown>) =>
    request<{ incident: Incident }>(`/incidents/${encodeURIComponent(id)}`, { method: 'PATCH', body: JSON.stringify(body) }),

  getNotifications: () => request<{ notifications: TeamNotification[] }>('/notifications'),
  updateNotification: (id: string, body: { read?: boolean; archived?: boolean }) =>
    request<{ notification: TeamNotification }>(`/notifications/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  markAllNotificationsRead: () => request<{ ok: boolean }>('/notifications/mark-all-read', { method: 'POST' }),

  getDocuments: () => request<{ documents: KnowledgeDocument[] }>('/documents'),
  createDocument: (body: Record<string, unknown>) =>
    request<{ document: KnowledgeDocument }>('/documents', { method: 'POST', body: JSON.stringify(body) }),
  updateDocument: (id: string, body: Record<string, unknown>) =>
    request<{ document: KnowledgeDocument }>(`/documents/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  deleteDocument: (id: string) =>
    request<{ ok: boolean }>(`/documents/${encodeURIComponent(id)}`, { method: 'DELETE' }),

  getIntegrations: () => request<{ integrations: IntegrationPublic[] }>('/integrations'),
  configureIntegration: (id: IntegrationId, body: { endpointUrl?: string; secret?: string }) =>
    request<{ integration: IntegrationPublic }>(`/integrations/${encodeURIComponent(id)}`, {
      method: 'PUT',
      body: JSON.stringify(body),
    }),
  testIntegration: (id: IntegrationId) =>
    request<{ ok: boolean; integration: IntegrationPublic }>(`/integrations/${encodeURIComponent(id)}/test`, {
      method: 'POST',
    }),
  disconnectIntegration: (id: IntegrationId) =>
    request<{ integration: IntegrationPublic }>(`/integrations/${encodeURIComponent(id)}/disconnect`, {
      method: 'POST',
    }),

  getTeam: () => request<{ organization: Organization; teams: Team[]; members: UserPublic[] }>('/team/members'),
  addMember: (body: { email: string; name: string; password: string; role: Role }) =>
    request<{ member: UserPublic }>('/team/members', { method: 'POST', body: JSON.stringify(body) }),
  updateMember: (id: string, body: { role?: Role; status?: 'active' | 'suspended' }) =>
    request<{ member: UserPublic }>(`/team/members/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),

  getPolicies: () => request<{ policies: GovernancePolicy[] }>('/policies'),
  deletePolicy: (id: string) =>
    request<{ ok: boolean }>(`/policies/${encodeURIComponent(id)}`, { method: 'DELETE' }),

  getBudgets: () => request<{ budgets: BudgetLimit[] }>('/budgets'),
  createBudget: (body: Record<string, unknown>) =>
    request<{ budget: BudgetLimit }>('/budgets', { method: 'POST', body: JSON.stringify(body) }),
  deleteBudget: (id: string) =>
    request<{ ok: boolean }>(`/budgets/${encodeURIComponent(id)}`, { method: 'DELETE' }),

  getBrowser: () => request<BrowserPluginState>('/plugins/browser'),
  getBrowserPicture: () => request<{ jpeg?: string | null }>('/plugins/browser/picture'),
  setBrowser: (level: BrowserLevel, sites: string[], account: string | null) =>
    request<{ ok: boolean }>('/plugins/browser', { method: 'PUT', body: JSON.stringify({ level, sites, account }) }),
  setBrowserCookies: (file: unknown) =>
    request<{ kept: number; left_out: number }>('/plugins/browser/cookies', { method: 'PUT', body: JSON.stringify({ file }) }),
  forgetBrowserCookies: (site: string) =>
    request<{ ok: boolean }>(`/plugins/browser/cookies/${encodeURIComponent(site)}`, { method: 'DELETE' }),

  getAuditLogs: () => request<{ auditLogs: AuditEvent[] }>('/audit-logs'),
  verifyAuditChain: () => request<AuditVerifyResult>('/audit-logs/verify'),

  // Phase 8 — Engineering Verticals
  getVerticals: () => request<{ verticals: EngineeringVertical[] }>('/verticals'),
  createVertical: (body: Record<string, unknown>) =>
    request<{ vertical: EngineeringVertical }>('/verticals', { method: 'POST', body: JSON.stringify(body) }),
  updateVertical: (id: string, body: Record<string, unknown>) =>
    request<{ vertical: EngineeringVertical }>(`/verticals/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  deleteVertical: (id: string) =>
    request<{ ok: boolean }>(`/verticals/${encodeURIComponent(id)}`, { method: 'DELETE' }),

  // Phase 8 — Central Brain & Orchestration
  getBrainContext: (projectId?: string) =>
    request<{ context: ProjectContextBundle }>(
      projectId ? `/brain/context?projectId=${encodeURIComponent(projectId)}` : '/brain/context',
    ),
  /** The project brain from the Rust control plane, not the local JSON store. */
  launchPlan: (body: { projectId: string; goal: string; orders: string[]; turnId?: string; save?: boolean }) =>
    request<{ runId: string; tasks: Array<{ taskId: string; title: string; agent: string }> }>('/brain/launch', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  /** The plans of the chat, newest first. */
  chatPlans: (deleted = false) => request<{ plans: ChatPlan[] }>(`/orchestrator/plans${deleted ? '?deleted=true' : ''}`),
  updateChatPlan: (turnId: string, body: { deleted?: boolean; orders?: string[] }) =>
    request<ChatPlan>(`/orchestrator/plans/${encodeURIComponent(turnId)}`, { method: 'PATCH', body: JSON.stringify(body) }),
  /** What another Brain knows, asked now and kept nowhere. No name when there is none for who asks. */
  askBrainBeside: (q: string) => request<{ name: string | null; problem: string | null; found: Array<{ title: string; text: string; when: string | null }> }>(`/brain/beside?${new URLSearchParams({ q })}`),
  /** The agents in terminals of the machine of the server, for who set it up. */
  terminals: () => request<{ available: boolean; writable: boolean; terminals: AgentTerminal[] }>('/terminals'),
  writeTerminal: (id: string, text: string) => request<void>('/terminals/message', { method: 'POST', body: JSON.stringify({ id, text }) }),
  /** The other machines where a project can live. */
  answerTerminal: (id: string, mark: string, option: number) => request<void>('/terminals/answer', { method: 'POST', body: JSON.stringify({ id, mark, option }) }),
  terminalMachines: () => request<{ machines: TerminalMachine[] }>('/terminals/machines'),
  /** Starts an agent where the project lives. It goes on when the app is closed. */
  startTerminal: (projectId: string, task: string) => request<{ id: string }>('/terminals', { method: 'POST', body: JSON.stringify({ projectId, task }) }),
  terminalScreen: (id: string) => request<{ text: string; question?: TerminalQuestion }>(`/terminals/screen?${new URLSearchParams({ id })}`),
  /** The skills and the prompts kept as files on the machine of the server. */
  library: () => request<{ entries: LibraryEntry[] }>('/library'),
  libraryEntry: (kind: LibraryKind, id: string) => request<LibraryDocument>(`/library/entry?${new URLSearchParams({ kind, id })}`),
  saveLibrary: (body: { kind: LibraryKind; id: string; text: string; revision?: string }) =>
    request<LibraryDocument>('/library/entry', { method: 'PUT', body: JSON.stringify(body) }),
  deleteLibrary: (kind: LibraryKind, id: string) => request<void>(`/library/entry?${new URLSearchParams({ kind, id })}`, { method: 'DELETE' }),
  restoreLibrary: (kind: LibraryKind, id: string) => request<LibraryDocument>('/library/restore', { method: 'POST', body: JSON.stringify({ kind, id }) }),
  /** A first version, written from a sentence and not saved. */
  draftLibrary: (kind: LibraryKind, ask: string) => request<{ id: string; text: string }>('/library/draft', { method: 'POST', body: JSON.stringify({ kind, ask }) }),
  trySkill: (text: string) => request<{ cases: SkillTrialCase[] }>('/library/trial', { method: 'POST', body: JSON.stringify({ text }) }),
  lessons: (projectId: string) => request<Lesson[]>(`/projects/${encodeURIComponent(projectId)}/lessons`),
  decideLesson: (id: string, status: Lesson['status'], check?: string) => request<Lesson>(`/lessons/${encodeURIComponent(id)}`, { method: 'PATCH', body: JSON.stringify({ status, check }) }),
  planTasks: (ids: string[]) =>
    request<{ tasks: Array<{ taskId: string; status: string; summary?: string }> }>(`/plan/tasks?ids=${encodeURIComponent(ids.join(','))}`),
  getBrainSessions: () => request<{ sessions: BrainSession[] }>('/brain/sessions'),
  createBrainSession: (body: { title?: string; projectId?: string }) =>
    request<{ session: BrainSession }>('/brain/sessions', { method: 'POST', body: JSON.stringify(body) }),
  deleteBrainSession: (id: string) =>
    request<{ ok: boolean }>(`/brain/sessions/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  sendBrainMessage: (
    sessionId: string,
    body: { content: string; projectId?: string; modeHint?: OrchestrationMode; createTasks?: boolean },
  ) =>
    request<{
      session: BrainSession;
      plan: OrchestrationPlan;
      approval: Approval | null;
      memoriesUsed: MemoryEntry[];
      modelResolution: ModelRouteResolution;
    }>(`/brain/sessions/${encodeURIComponent(sessionId)}/messages`, {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  getBrainPlans: () => request<{ plans: OrchestrationPlan[] }>('/brain/plans'),
  addPlanReviewComment: (planId: string, body: Pick<ArtifactComment, 'planRevision' | 'targetKey' | 'targetLabel' | 'body'>) =>
    request<{ comment: ArtifactComment }>(`/brain/plans/${encodeURIComponent(planId)}/review-comments`, {
      method: 'POST', body: JSON.stringify(body),
    }),
  attachPlanEvidence: (
    planId: string,
    body: { kind: EvidenceKind; title: string; summary: string; url?: string; stepId?: string },
  ) =>
    request<{ plan: OrchestrationPlan; evidence: EvidenceReference }>(
      `/brain/plans/${encodeURIComponent(planId)}/evidence`,
      { method: 'POST', body: JSON.stringify(body) },
    ),
  completeBrainPlan: (planId: string) =>
    request<{ plan: OrchestrationPlan; memoryEntry: MemoryEntry }>(
      `/brain/plans/${encodeURIComponent(planId)}/complete`,
      { method: 'POST' },
    ),

  // Phase 8 — Central Structured Brain Memory
  getMemoryEntries: (params?: { type?: string; projectId?: string; verticalId?: string; includeInvalidated?: boolean; q?: string }) => {
    const qs = new URLSearchParams();
    if (params?.type) qs.set('type', params.type);
    if (params?.projectId) qs.set('projectId', params.projectId);
    if (params?.verticalId) qs.set('verticalId', params.verticalId);
    if (params?.includeInvalidated) qs.set('includeInvalidated', 'true');
    if (params?.q) qs.set('q', params.q);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return request<{ entries: MemoryEntry[] }>(`/memory${suffix}`);
  },
  createMemoryEntry: (body: Record<string, unknown>) =>
    request<{ entry: MemoryEntry }>('/memory', { method: 'POST', body: JSON.stringify(body) }),
  updateMemoryEntry: (id: string, body: Record<string, unknown>) =>
    request<{ entry: MemoryEntry; supersededEntry?: MemoryEntry }>(`/memory/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  invalidateMemoryEntry: (id: string, reason: string) =>
    request<{ entry: MemoryEntry }>(`/memory/${encodeURIComponent(id)}/invalidate`, {
      method: 'POST',
      body: JSON.stringify({ reason }),
    }),

  // Phase 8 — Configurable Model Router
  getModelRoutes: () => request<{ routes: ModelRoute[] }>('/model-routes'),
  createModelRoute: (body: Record<string, unknown>) =>
    request<{ route: ModelRoute }>('/model-routes', { method: 'POST', body: JSON.stringify(body) }),
  updateModelRoute: (id: string, body: Record<string, unknown>) =>
    request<{ route: ModelRoute }>(`/model-routes/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  deleteModelRoute: (id: string) =>
    request<{ ok: boolean }>(`/model-routes/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  resolveModelRoute: (body: { verticalIds?: string[]; taskTypes?: string[]; complexity?: string; requireTools?: boolean }) =>
    request<ModelRouteResolution>('/model-routes/resolve', { method: 'POST', body: JSON.stringify(body) }),

  listFolders: (path = '') =>
    request<{ path: string; parent: string | null; folders: Array<{ name: string; path: string; git: boolean }> }>(
      `/repositories/attach-local/folders?path=${encodeURIComponent(path)}`,
    ),
  attachLocalRepository: (body: { projectId: string; localPath: string; name?: string }) =>
    request<{ repository: Repository; alreadyAttached?: boolean }>('/repositories/attach-local', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  /** The folder is always chosen by a person: in the desktop app by its own dialog, in a browser by `pick`. */
  async chooseAndAttachLocalRepository(projectId: string, pick: () => Promise<string | null>) {
    const editor = window.kepler?.workspaceEditor;
    const localPath = editor ? await editor.chooseRepository() : await pick();
    if (!localPath) return null;
    return api.attachLocalRepository({ projectId, localPath });
  },
  indexRepository: (repositoryId: string, again = false) =>
    request<{ repository: Repository; files: number; unchanged: boolean }>(`/repositories/${encodeURIComponent(repositoryId)}/index`, {
      method: 'POST',
      body: JSON.stringify({ again }),
    }),
  checkProject: (projectId: string, plugin: string) =>
    request<ProjectCheck>(`/projects/${encodeURIComponent(projectId)}/checks/${encodeURIComponent(plugin)}`, { method: 'POST' }),
  getSpeech: () => request<{ available: boolean }>('/speech'),
  speak: (text: string) => request<{ wav: string }>('/speech', { method: 'POST', body: JSON.stringify({ text }) }),
  getCodeMap: (repositoryId: string, inside: string) => request<CodeMap>(`/repositories/${encodeURIComponent(repositoryId)}/map?${new URLSearchParams({ inside })}`),
  getCodeMapFiles: (repositoryId: string, inside: string, part: string | null, search: string) =>
    request<{ total: number; files: CodeFile[] }>(
      `/repositories/${encodeURIComponent(repositoryId)}/map/files?${new URLSearchParams({ inside, ...(part === null ? {} : { part }), search })}`,
    ),

  // Phase 9 — Multi-Agent Parallel Execution, Workspaces, Collaboration, Review & Delivery
  getSchedulerStatus: () =>
    request<{ config: SchedulerConfig; activeConcurrentSteps: number; availableCapacity: number }>('/brain/scheduler'),
  scheduleBrainPlan: (planId: string) =>
    request<{
      plan: OrchestrationPlan;
      scheduledCount: number;
      skipped: Array<{ stepId: string; reason: string }>;
      workspaces: ExecutionWorkspace[];
      dispatchedRuns: AgentRun[];
    }>(`/brain/plans/${encodeURIComponent(planId)}/schedule`, { method: 'POST' }),
  pauseBrainPlan: (planId: string) =>
    request<{ plan: OrchestrationPlan }>(`/brain/plans/${encodeURIComponent(planId)}/pause`, { method: 'POST' }),
  resumeBrainPlan: (planId: string) =>
    request<{ plan: OrchestrationPlan }>(`/brain/plans/${encodeURIComponent(planId)}/resume`, { method: 'POST' }),
  cancelBrainPlan: (planId: string) =>
    request<{ plan: OrchestrationPlan }>(`/brain/plans/${encodeURIComponent(planId)}/cancel`, { method: 'POST' }),
  retryPlanStep: (planId: string, stepId: string) =>
    request<{ plan: OrchestrationPlan }>(
      `/brain/plans/${encodeURIComponent(planId)}/steps/${encodeURIComponent(stepId)}/retry`,
      { method: 'POST' },
    ),
  getPlanWorkspaces: (planId: string) =>
    request<{ workspaces: ExecutionWorkspace[] }>(`/brain/plans/${encodeURIComponent(planId)}/workspaces`),
  getWorkspaceDiff: (workspaceId: string) =>
    request<{ workspace: ExecutionWorkspace; changedFiles: string[]; diff: string; status: string; error?: string }>(
      `/brain/workspaces/${encodeURIComponent(workspaceId)}/diff`,
    ),
  cleanupWorkspace: (workspaceId: string) =>
    request<{ workspace: ExecutionWorkspace }>(`/brain/workspaces/${encodeURIComponent(workspaceId)}`, { method: 'DELETE' }),
  createPlanArtifact: (
    planId: string,
    body: { kind: CollaborationArtifactKind; title: string; summary: string; verticalId?: string; stepId?: string; filePaths?: string[] },
  ) =>
    request<{ plan: OrchestrationPlan; artifact: CollaborationArtifact }>(
      `/brain/plans/${encodeURIComponent(planId)}/artifacts`,
      { method: 'POST', body: JSON.stringify(body) },
    ),
  getPlanReviews: (planId: string) =>
    request<{ reviews: ReviewReport[] }>(`/brain/plans/${encodeURIComponent(planId)}/reviews`),
  runPlanReview: (planId: string) =>
    request<{ plan: OrchestrationPlan; review: ReviewReport }>(
      `/brain/plans/${encodeURIComponent(planId)}/review`,
      { method: 'POST' },
    ),
  decideReview: (reviewId: string, body: { decision: 'approve' | 'reject'; note?: string; githubHead?: { repositoryId: string; branch: string; sha: string } }) =>
    request<{ review: ReviewReport; plan?: OrchestrationPlan }>(
      `/brain/reviews/${encodeURIComponent(reviewId)}/decide`,
      { method: 'POST', body: JSON.stringify(body) },
    ),
  deliverBrainPlan: (planId: string, body?: { createPullRequest?: boolean; headBranch?: string; repositoryId?: string; prTitle?: string }) =>
    request<{ plan: OrchestrationPlan; prUrl?: string; prWarning?: string }>(
      `/brain/plans/${encodeURIComponent(planId)}/deliver`,
      { method: 'POST', body: JSON.stringify(body ?? {}) },
    ),

  getBenchBoard: () => request<import('../../../shared/benchBoard').BenchBoard>('/brain/bench'),

  // Phase 10 — Engineering Governor, Policy Authority, Agent Skills, Capability Registry, SBOM & Benchmark
  getGovernorSummary: () =>
    request<{
      decisions: GovernanceDecision[];
      skills: AgentSkill[];
      capabilities: CapabilityRegistryEntry[];
      modelRoutes: ModelRoute[];
      continuousReports: ContinuousEngineeringReport[];
      benchmarkRuns: ModelBenchmarkRun[];
      telemetrySpans: TelemetrySpan[];
      metrics: {
        totalDecisions: number;
        awaitingApproval: number;
        challengedDecisions: number;
        approvedSkills: number;
        quarantinedSkills: number;
        connectedCapabilities: number;
        totalCapabilities: number;
        totalTraces: number;
      };
    }>('/governor/summary'),
  createGovernorDecision: (body: {
    title: string;
    objective: string;
    responsibility: BrainResponsibility;
    priority: TaskPriority;
    scope?: string;
    projectId?: string;
    budgetLimitUsd: number;
    riskLevel: RiskLevel;
    destructive: boolean;
    requestedTools: string[];
    requestedSkillSlugs?: string[];
    proposedBy?: 'human' | 'brain' | 'model' | 'continuous_engineering';
    proposedByModelId?: string;
  }) =>
    request<{ decision: GovernanceDecision }>('/governor/decisions', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  authorizeGovernorDecision: (decisionId: string, body: { decision: 'approve' | 'reject'; note?: string }) =>
    request<{ decision: GovernanceDecision }>(`/governor/decisions/${encodeURIComponent(decisionId)}/authorize`, {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  challengeGovernorDecision: (
    decisionId: string,
    body: { verticalId: string; category: DecisionChallenge['category']; severity: DecisionChallenge['severity']; objection: string; requiredAction: string },
  ) =>
    request<{ decision: GovernanceDecision; challenge: DecisionChallenge }>(
      `/governor/decisions/${encodeURIComponent(decisionId)}/challenge`,
      { method: 'POST', body: JSON.stringify(body) },
    ),
  resolveDecisionChallenge: (decisionId: string, challengeId: string, resolutionNote: string) =>
    request<{ decision: GovernanceDecision; challenge: DecisionChallenge }>(
      `/governor/decisions/${encodeURIComponent(decisionId)}/challenges/${encodeURIComponent(challengeId)}/resolve`,
      { method: 'POST', body: JSON.stringify({ resolutionNote }) },
    ),
  ingestAgentSkill: (body: {
    slug: string;
    name: string;
    description?: string;
    version?: string;
    category?: string;
    sourceType?: 'local_skill_md' | 'remote_mcp_extension';
    sourceUrl?: string;
    markdownBody: string;
  }) =>
    request<{ skill: AgentSkill }>('/governor/skills/ingest', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  reviewAgentSkill: (skillId: string, decision: 'approve' | 'quarantine' | 'deprecate') =>
    request<{ skill: AgentSkill }>(`/governor/skills/${encodeURIComponent(skillId)}/review`, {
      method: 'POST',
      body: JSON.stringify({ decision }),
    }),
  proposeSkillUpdate: (skillId: string, body: { proposedVersion: string; rationale: string; markdownDelta: string }) =>
    request<{ skill: AgentSkill }>(`/governor/skills/${encodeURIComponent(skillId)}/propose-update`, {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  decideSkillUpdate: (skillId: string, decision: 'approve' | 'reject') =>
    request<{ skill: AgentSkill }>(`/governor/skills/${encodeURIComponent(skillId)}/decide-update`, {
      method: 'POST',
      body: JSON.stringify({ decision }),
    }),
  updateCapabilityToolPolicy: (capId: string, toolName: string, body: { allowedByPolicy?: boolean; requiresApproval?: boolean }) =>
    request<{ capability: CapabilityRegistryEntry }>(
      `/governor/capabilities/${encodeURIComponent(capId)}/tools/${encodeURIComponent(toolName)}`,
      { method: 'PATCH', body: JSON.stringify(body) },
    ),
  runContinuousEngineeringScan: (body?: { projectId?: string; createDecisions?: boolean }) =>
    request<{ report: ContinuousEngineeringReport; createdDecisions: GovernanceDecision[] }>('/governor/continuous/scan', {
      method: 'POST',
      body: JSON.stringify(body ?? {}),
    }),
  updateModelRoleRoute: (
    routeId: string,
    body: { endpointUrl?: string; modelId?: string; toolCallParser?: string; enabled?: boolean; maxReasoningLoops?: number },
  ) =>
    request<{ route: ModelRoute }>(`/governor/model-roles/${encodeURIComponent(routeId)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  runAutCirBenchmark: (routeId?: string) =>
    request<{ benchmarkRun: ModelBenchmarkRun }>('/governor/benchmarks/run', {
      method: 'POST',
      body: JSON.stringify({ routeId }),
    }),

  // Phase 11 — Live Autonomous Engineering (Capabilities, Model Comparison, Mandates, Closed-Loop, Daemon)
  getAutonomousOverview: () =>
    request<{
      latestCapabilities: CapabilityActivationSnapshot | null;
      capabilityHistoryCount: number;
      otlpConfig: { endpointUrl: string; credentialSource: 'vault' | 'env' | 'none' };
      modelRoutes: Array<ModelRoute & { hasSecret?: boolean; secretSource?: 'vault' | 'env' | 'none' }>;
      modelComparisons: ModelComparisonReport[];
      mandates: AutonomousMandate[];
      signals: PortfolioSignal[];
      workflows: ClosedLoopWorkflow[];
      daemonState: DaemonRuntimeState & { processedIdempotencyKeysCount: number };
      readiness: PortfolioReadinessReport;
      defaultMandatePrompt: string;
    }>('/autonomous/overview'),
  probeLiveCapabilities: () =>
    request<{ snapshot: CapabilityActivationSnapshot }>('/autonomous/capabilities/probe', { method: 'POST' }),
  updateCapabilityCredentials: (body: {
    targetType: 'model_route' | 'otlp';
    routeId?: string;
    endpointUrl?: string;
    modelId?: string;
    apiKey?: string;
    otlpEndpoint?: string;
    otlpAuthHeader?: string;
  }) =>
    request<{ route?: ModelRoute; otlpConfig?: { endpointUrl: string; credentialSource: string } }>(
      '/autonomous/capabilities/credentials',
      { method: 'PATCH', body: JSON.stringify(body) },
    ),
  addModelCandidate: (body: {
    name: string;
    modelId: string;
    role: ModelRole;
    endpointUrl?: string;
    apiKey?: string;
    toolCallParser?: string;
  }) =>
    request<{ route: ModelRoute }>('/autonomous/models/candidates', { method: 'POST', body: JSON.stringify(body) }),
  compareModelsForRole: (body: { targetRole: ModelRole; routeIds?: string[]; autoSelect?: boolean }) =>
    request<{ report: ModelComparisonReport; benchmarkRuns: ModelBenchmarkRun[] }>('/autonomous/models/compare', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  createAutonomousMandate: (body: {
    repositoryId: string;
    title?: string;
    mandatePrompt?: string;
    autonomyMode?: MandateAutonomyMode;
    intervalSeconds?: number;
    maxCycleBudgetUsd?: number;
    checks?: MandateCheckScope[];
  }) =>
    request<{ mandate: AutonomousMandate }>('/autonomous/mandates', { method: 'POST', body: JSON.stringify(body) }),
  updateAutonomousMandate: (
    id: string,
    body: { status?: 'active' | 'paused'; autonomyMode?: MandateAutonomyMode; intervalSeconds?: number; maxCycleBudgetUsd?: number; resetBudget?: boolean },
  ) =>
    request<{ mandate: AutonomousMandate }>(`/autonomous/mandates/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  runMandateCycleNow: (id: string) =>
    request<{ mandate: AutonomousMandate; newSignals: PortfolioSignal[]; workflows: ClosedLoopWorkflow[]; resumedCount: number; summary: string }>(
      `/autonomous/mandates/${encodeURIComponent(id)}/run`,
      { method: 'POST' },
    ),
  authorizeClosedLoopWorkflow: (id: string, body: { decision: 'approve' | 'reject'; note?: string }) =>
    request<{ workflow: ClosedLoopWorkflow }>(`/autonomous/workflows/${encodeURIComponent(id)}/authorize`, {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  retryClosedLoopWorkflow: (id: string) =>
    request<{ workflow: ClosedLoopWorkflow }>(`/autonomous/workflows/${encodeURIComponent(id)}/retry`, {
      method: 'POST',
    }),
  controlAutonomousDaemon: (body: { enabled?: boolean; tickIntervalSeconds?: number; action?: 'tick'; forceDue?: boolean }) =>
    request<{
      daemonState: DaemonRuntimeState & { processedIdempotencyKeysCount: number };
      tickResult: {
        tickAt: string;
        mandatesEvaluated: number;
        newSignalsDetected: number;
        workflowsLaunched: number;
        workflowsResumed: number;
        errors: string[];
      } | null;
    }>('/autonomous/daemon/control', { method: 'POST', body: JSON.stringify(body) }),
  triggerCrashRecovery: () =>
    request<{
      recovery: { recoveredIds: string[]; exhaustedIds: string[]; summary: string };
      daemonState: DaemonRuntimeState & { processedIdempotencyKeysCount: number };
    }>('/autonomous/daemon/recover', { method: 'POST' }),

  // Phase 11 — Herdr Multi-CLI Execution Fabric (Replaceable Provider + Vertical Agent Bindings)
  getHerdrStatus: () =>
    request<{
      runtime: HerdrRuntimeStatus;
      catalog: HerdrCliProfile[];
      sessions: HerdrSession[];
      machines: HerdrMachine[];
      registeredAgents: Agent[];
      verticalCliBindings: Record<string, string>;
      architecture: {
        brain: string;
        controlPlane: string;
        executionFabric: Array<{ id: string; name: string; role: string; replaceable: boolean }>;
      };
    }>('/autonomous/herdr/status'),
  reconcileHerdrSessions: (body?: { machineId?: string; projectId?: string }) =>
    request<{ result: HerdrReconcileResult; sessions: HerdrSession[] }>('/autonomous/herdr/reconcile', {
      method: 'POST',
      body: JSON.stringify(body ?? {}),
    }),
  bindVerticalToHerdrCli: (verticalId: string, cliId: string) =>
    request<{ verticalId: string; cliId: string; verticalCliBindings: Record<string, string> }>(
      '/autonomous/herdr/vertical-binding',
      { method: 'PATCH', body: JSON.stringify({ verticalId, cliId }) },
    ),
  registerHerdrCliAgent: (cliId: string) =>
    request<{ agent: Agent; alreadyRegistered: boolean }>('/autonomous/herdr/register-cli', {
      method: 'POST',
      body: JSON.stringify({ cliId }),
    }),
  routePlanToHerdr: (planId: string, spawnSessions: boolean, repositoryId?: string) =>
    request<{ planId: string; recommendations: HerdrRoutingRecommendation[]; createdSessions: HerdrSession[] }>(
      '/autonomous/herdr/route-plan',
      { method: 'POST', body: JSON.stringify({ planId, spawnSessions, repositoryId }) },
    ),
  spawnHerdrSession: (body: {
    cliId?: string;
    agentId?: string;
    machineId?: string;
    streamSessionId?: string;
    projectId?: string;
    repositoryId?: string;
    verticalId?: string;
    planId?: string;
    stepId?: string;
    title?: string;
    initialPrompt?: string;
    /** The model this CLI should run, from its own list. Omitted runs the CLI default. */
    model?: string;
    remoteCwd?: string;
    activeSkillSlugs?: string[];
    activeMcpIds?: string[];
    activePluginIds?: string[];
    budgetLimitUsd?: number;
    idleTimeoutMinutes?: number;
    mcp?: { endpoint: string; tools: string[]; bearerTokenEnv?: string };
  }) =>
    request<{ session: HerdrSession }>('/autonomous/herdr/sessions', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  sendHerdrSessionPrompt: (sessionId: string, input: string | { reviewCommentId: string }) =>
    request<{ session: HerdrSession; dispatch: { ok: boolean; notInstalled?: boolean; detail: string } }>(
      `/autonomous/herdr/sessions/${encodeURIComponent(sessionId)}/send`,
      { method: 'POST', body: JSON.stringify(typeof input === 'string' ? { prompt: input } : input) },
    ),
  sendHerdrKeys: (sessionId: string, key: HerdrControlKey) =>
    request<{ session: HerdrSession; ok: boolean; detail: string }>(
      `/autonomous/herdr/sessions/${encodeURIComponent(sessionId)}/keys`,
      { method: 'POST', body: JSON.stringify({ key }) },
    ),
  splitHerdrPane: (sessionId: string, direction: 'right' | 'down' = 'right') =>
    request<{ session: HerdrSession; ok: boolean; splitPaneId?: string; detail: string }>(
      `/autonomous/herdr/sessions/${encodeURIComponent(sessionId)}/split`,
      { method: 'POST', body: JSON.stringify({ direction }) },
    ),
  respondToMissionMcp: (sessionId: string, tool: string, decision: 'allow' | 'deny') =>
    request<{ ok: boolean }>(`/autonomous/herdr/sessions/${encodeURIComponent(sessionId)}/mcp-approval`, {
      method: 'POST', body: JSON.stringify({ tool, decision }),
    }),
  captureHerdrSessionOutput: (sessionId: string) =>
    request<{ session: HerdrSession; captureOk: boolean; notInstalled: boolean }>(
      `/autonomous/herdr/sessions/${encodeURIComponent(sessionId)}/capture`,
      { method: 'POST' },
    ),
  collectHerdrSessionEvidence: (sessionId: string, planId?: string) =>
    request<{ session: HerdrSession; evidence: HerdrStructuredEvidence }>(
      `/autonomous/herdr/sessions/${encodeURIComponent(sessionId)}/collect-evidence`,
      { method: 'POST', body: JSON.stringify({ planId }) },
    ),
  getHerdrSessionDiff: (sessionId: string) =>
    request<{ sessionId: string; branchName?: string; diff: HerdrDiffSummary }>(
      `/autonomous/herdr/sessions/${encodeURIComponent(sessionId)}/diff`,
    ),
  commitHerdrSession: (sessionId: string, message: string) =>
    request<{ ok: boolean; commitSha?: string; message?: string; session: HerdrSession }>(
      `/autonomous/herdr/sessions/${encodeURIComponent(sessionId)}/commit`,
      { method: 'POST', body: JSON.stringify({ message }) },
    ),
  /** G-PUBBLICA: the files that applying the branch would change, with the hash to send back to confirm them. */
  previewHerdrApply: (sessionId: string) =>
    request<{
      ok: boolean;
      preview: { changes: { path: string; status: string }[]; removed: string[]; hash: string; summary: string };
    }>(`/autonomous/herdr/sessions/${encodeURIComponent(sessionId)}/apply-preview`, { method: 'POST' }),
  applyHerdrSession: (sessionId: string, confirmChanges?: string) =>
    request<{ ok: boolean; mergedBranch?: string; targetBranch?: string; session: HerdrSession }>(
      `/autonomous/herdr/sessions/${encodeURIComponent(sessionId)}/apply`,
      { method: 'POST', body: JSON.stringify({ confirmChanges }) },
    ),
  openHerdrSessionPr: (sessionId: string, body?: { title?: string; body?: string }) =>
    request<{ ok: boolean; prUrl: string; prNumber: number; session: HerdrSession }>(
      `/autonomous/herdr/sessions/${encodeURIComponent(sessionId)}/open-pr`,
      { method: 'POST', body: JSON.stringify(body ?? {}) },
    ),
  closeHerdrWorktree: (sessionId: string) =>
    request<{ ok: boolean; session: HerdrSession }>(
      `/autonomous/herdr/sessions/${encodeURIComponent(sessionId)}/close-worktree`,
      { method: 'POST' },
    ),
  stopHerdrSession: (sessionId: string) =>
    request<{ session: HerdrSession }>(`/autonomous/herdr/sessions/${encodeURIComponent(sessionId)}/stop`, {
      method: 'POST',
    }),

  // Phase 12 — SQLite Stats, Streaming LLM Brain, Web-Electron Parity, & Full Agent/Vertical CRUD
  getStorageStats: () =>
    request<{
      storage: { engine: 'postgres' | 'sqlite-wal' | 'json-fallback'; dbPath: string; auditRows: number; streamTurns: number };
      realtime: { connectedClients: number };
      llm: { geminiConfigured: boolean; configuredModelRoutes: number };
      vaultKeyMode?: 'persistent' | 'ephemeral';
      mcpStdioPool?: { activeConnections: number; maxConnections: number; entries: Array<{ serverId: string; command: string; toolCount: number; lastUsedAt: string }> };
      hostWorkspaceEnabled: boolean;
    }>('/storage/stats'),
  queryWorkspaceCodeIntel: (body: {
    filePath?: string;
    line?: number;
    column?: number;
    symbol?: string;
    content?: string;
    projectId?: string;
  }) =>
    request<{
      symbol: string;
      definitions: Array<{ path: string; line: number; column: number; kind: string; signature: string }>;
      hover: { symbol: string; signature: string; documentation?: string; definedIn: string; line: number } | null;
      suggestions: string[];
    }>('/workspace/code-intel', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  listStreamTurns: (sessionId: string) =>
    request<{ turns: ClientRichBrainTurn[]; checkpoints?: ClientBrainCheckpoint[]; telemetry?: ClientSessionTelemetry }>(
      `/brain/stream/sessions/${encodeURIComponent(sessionId)}/turns`,
    ),

  attachCurrentWorkspace: (projectId?: string, localPath?: string) =>
    request<{ repository: Repository; attached: boolean }>('/workspace/attach-current', {
      method: 'POST',
      body: JSON.stringify({ projectId, localPath }),
    }),

  cloneGitHubWorkspace: (url: string, projectId?: string) =>
    request<{ ok: boolean; repository: Repository }>('/workspace/clone-github', {
      method: 'POST',
      body: JSON.stringify({ url, projectId }),
    }),

  getWorkspaceFiles: (projectId?: string, repositoryId?: string) => {
    const q = new URLSearchParams();
    if (projectId) q.set('projectId', projectId);
    if (repositoryId) q.set('repositoryId', repositoryId);
    const qs = q.toString();
    return request<{ attached: boolean; repoFullName?: string; files: Array<{ path: string; size: number }> }>(
      `/workspace/files${qs ? `?${qs}` : ''}`,
    );
  },

  getWorkspaceFile: (path: string, projectId?: string) => {
    const q = new URLSearchParams({ path });
    if (projectId) q.set('projectId', projectId);
    return request<{ path: string; content: string }>(`/workspace/file?${q.toString()}`);
  },

  applyDiffHunk: (body: {
    filePath: string;
    before: string;
    after: string;
    projectId?: string;
    repositoryId?: string;
    sessionId?: string;
    turnId?: string;
    artifactId?: string;
    hunkId?: string;
  }) =>
    request<{ ok: boolean; filePath: string; checkpointId?: string }>('/workspace/file/apply-diff', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  updateDiffHunkStatus: (body: {
    sessionId?: string;
    turnId?: string;
    artifactId?: string;
    hunkId: string;
    status: 'pending' | 'accepted' | 'rejected';
    checkpointId?: string;
  }) =>
    request<{ ok: boolean; updated: boolean; hunkId: string; status: 'pending' | 'accepted' | 'rejected' }>(
      '/brain/stream/artifacts/hunk-status',
      { method: 'POST', body: JSON.stringify(body) },
    ),

  listSessionCheckpoints: (sessionId: string) =>
    request<{ checkpoints: ClientBrainCheckpoint[] }>(
      `/brain/stream/sessions/${encodeURIComponent(sessionId)}/checkpoints`,
    ),

  restoreCheckpoint: (checkpointId: string, body?: { projectId?: string; truncateThread?: boolean; onlyIfUnchanged?: boolean }) =>
    request<{ ok: boolean; restoredFiles: string[]; truncatedTurns: number; checkpoint: ClientBrainCheckpoint }>(
      `/brain/stream/checkpoints/${encodeURIComponent(checkpointId)}/restore`,
      { method: 'POST', body: JSON.stringify(body ?? {}) },
    ),

  getWorkspaceGitDiff: (projectId?: string) => {
    const q = projectId ? `?projectId=${encodeURIComponent(projectId)}` : '';
    return request<{
      attached: boolean;
      repoFullName?: string;
      branch: string;
      status: string;
      diff: string;
      note?: string;
    }>(`/workspace/git-diff${q}`);
  },

  listWorkspaceWorktrees: (projectId?: string) => {
    const q = projectId ? `?projectId=${encodeURIComponent(projectId)}` : '';
    return request<{ attached: boolean; repoFullName?: string; worktrees: ClientGitWorktree[] }>(
      `/workspace/worktrees${q}`,
    );
  },

  createWorkspaceWorktree: (branch: string, projectId?: string) =>
    request<{ ok: boolean; worktree: ClientGitWorktree }>('/workspace/worktrees', {
      method: 'POST',
      body: JSON.stringify({ branch, projectId }),
    }),

  getWorkspaceWorktreeDiff: (path: string, projectId?: string) => {
    const q = new URLSearchParams({ path });
    if (projectId) q.set('projectId', projectId);
    return request<{ ok: boolean; branch: string; mainBranch: string; status: string; diff: string; commitCount: number }>(
      `/workspace/worktrees/diff?${q.toString()}`,
    );
  },

  mergeWorkspaceWorktree: (path: string, commitMessage?: string, projectId?: string) =>
    request<{ ok: boolean; mergedBranch: string; mainBranch: string; output: string }>('/workspace/worktrees/merge', {
      method: 'POST',
      body: JSON.stringify({ path, commitMessage, projectId }),
    }),

  removeWorkspaceWorktree: (path: string, projectId?: string) =>
    request<{ ok: boolean }>('/workspace/worktrees', {
      method: 'DELETE',
      body: JSON.stringify({ path, projectId }),
    }),

  getAgentPlaces: () => request<AgentPlacesView>('/agent-places'),

  listStreamSessions: () =>
    request<{ sessions: ClientBrainSessionSummary[] }>('/brain/stream/sessions'),

  /** Ends the answer on the server: the model and the commands it runs. */
  stopStreamSession: (sessionId: string) =>
    request<{ stopped: number }>(`/brain/stream/sessions/${encodeURIComponent(sessionId)}/stop`, { method: 'POST' }),

  updateStreamSessionMeta: (sessionId: string, body: { title?: string; pinned?: boolean; archived?: boolean }) =>
    request<{ ok: boolean; sessionId: string }>(`/brain/stream/sessions/${encodeURIComponent(sessionId)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),

  deleteStreamSession: (sessionId: string) =>
    request<{ ok: boolean; deletedSessionId: string }>(`/brain/stream/sessions/${encodeURIComponent(sessionId)}`, {
      method: 'DELETE',
    }),

  forkStreamSession: (sessionId: string, title?: string) =>
    request<{ ok: boolean; sessionId: string; title: string; copiedTurns: number }>(
      `/brain/stream/sessions/${encodeURIComponent(sessionId)}/fork`,
      { method: 'POST', body: JSON.stringify({ title }) },
    ),

  exportAgentYaml: (agentId: string) =>
    request<{ filename: string; yaml: string }>(`/agents/${encodeURIComponent(agentId)}/export-yaml`),

  importAgentYaml: (yaml: string) =>
    request<AgentRegistration>('/agents/import-yaml', {
      method: 'POST',
      body: JSON.stringify({ yaml }),
    }).then((agent) => ({ agent: registrationToAgent(agent) })),

  /** The open terminals of every project. `running` says a program is at work in it. */
  listWebPtySessions: () => request<{ sessions: WebPtySession[] }>('/workspace/pty/sessions'),

  createWebPtySession: (body?: { projectId?: string; cols?: number; rows?: number }) =>
    request<{ ok: boolean; session: { id: string; cwdLabel: string; mode: string; createdAt: string } }>(
      '/workspace/pty/sessions',
      { method: 'POST', body: JSON.stringify(body ?? {}) },
    ),

  writeWebPtyInput: (sessionId: string, data: string) =>
    request<{ ok: boolean }>(`/workspace/pty/sessions/${encodeURIComponent(sessionId)}/input`, {
      method: 'POST',
      body: JSON.stringify({ data }),
    }),

  resizeWebPtySession: (sessionId: string, cols: number, rows: number) =>
    request<{ ok: boolean }>(`/workspace/pty/sessions/${encodeURIComponent(sessionId)}/resize`, {
      method: 'POST',
      body: JSON.stringify({ cols, rows }),
    }),

  closeWebPtySession: (sessionId: string) =>
    request<{ ok: boolean }>(`/workspace/pty/sessions/${encodeURIComponent(sessionId)}`, {
      method: 'DELETE',
    }),

  saveWorkspaceFile: (body: { path: string; content: string; projectId?: string; repositoryId?: string }) =>
    request<{ ok: boolean; path: string; bytes: number }>('/workspace/file', {
      method: 'PUT',
      body: JSON.stringify(body),
    }),

  searchWorkspaceFiles: (q: string, projectId?: string) => {
    const params = new URLSearchParams({ q });
    if (projectId) params.set('projectId', projectId);
    return request<{ query: string; matches: Array<{ path: string; line: number; text: string }> }>(
      `/workspace/search?${params.toString()}`,
    );
  },

  execWebShell: (command: string, projectId?: string) =>
    request<{
      ok: boolean;
      command: string;
      cwd: string;
      durationMs: number;
      stdout: string;
      stderr: string;
      exitCode?: number;
    }>('/workspace/shell/exec', {
      method: 'POST',
      body: JSON.stringify({ command, projectId }),
    }),

  // Phase 13 — Unified IDE Store (MCP Servers & Plugins) + Codebase Repo Study -> Central Brain
  getStoreMcpServers: () =>
    request<{ servers: InstalledMcpServer[]; curatedCatalog: CuratedMcpCatalogItem[] }>('/store/mcp'),
  installStoreMcpServer: (body: {
    curatedSlug?: string;
    name?: string;
    slug?: string;
    description?: string;
    transport?: 'http' | 'stdio';
    endpointUrl?: string;
    command?: string;
    category?: InstalledMcpServer['category'];
    tools?: string[];
    source?: 'curated' | 'registry' | 'custom';
  }) =>
    request<{ server: InstalledMcpServer; alreadyInstalled?: boolean }>('/store/mcp', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  updateStoreMcpServer: (
    id: string,
    body: { enabled?: boolean; endpointUrl?: string; command?: string; tools?: string[] },
  ) =>
    request<{ server: InstalledMcpServer }>(`/store/mcp/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  probeStoreMcpServer: (id: string) =>
    request<{ ok: boolean; server: InstalledMcpServer; latencyMs?: number }>(
      `/store/mcp/${encodeURIComponent(id)}/probe`,
      { method: 'POST' },
    ),
  setStoreMcpSecret: (id: string, secret: string, secretEnvVar?: string) =>
    request<{ ok: boolean; server: InstalledMcpServer }>(`/store/mcp/${encodeURIComponent(id)}/secret`, {
      method: 'PUT',
      body: JSON.stringify({ secret, secretEnvVar }),
    }),
  clearStoreMcpSecret: (id: string) =>
    request<{ ok: boolean; server: InstalledMcpServer }>(`/store/mcp/${encodeURIComponent(id)}/secret`, {
      method: 'DELETE',
    }),
  deleteStoreMcpServer: (id: string) =>
    request<{ ok: boolean }>(`/store/mcp/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  runWorkspacePluginAction: (body: {
    action: 'typecheck_workspace' | 'run_file_tests' | 'lint_file' | 'git_blame_file' | 'security_scan_file';
    filePath?: string;
    projectId?: string;
    repositoryId?: string;
  }) =>
    request<{
      ok: boolean;
      action: string;
      pluginName: string;
      filePath?: string;
      findings: Array<{ line: number; severity: 'high' | 'medium' | 'info'; rule: string; message: string }>;
      output: string;
      durationMs: number;
    }>('/workspace/plugin-action', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  getStorePlugins: () =>
    request<{ plugins: InstalledPlugin[]; curatedCatalog: CuratedPluginCatalogItem[] }>('/store/plugins'),
  installStorePlugin: (body: {
    curatedSlug?: string;
    name?: string;
    slug?: string;
    publisher?: string;
    version?: string;
    description?: string;
    category?: InstalledPlugin['category'];
    capabilities?: string[];
    source?: InstalledPlugin['source'];
    docsUrl?: string;
  }) =>
    request<{ plugin: InstalledPlugin; alreadyInstalled?: boolean }>('/store/plugins', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  updateStorePlugin: (id: string, body: { enabled?: boolean; endpointUrl?: string }) =>
    request<{ plugin: InstalledPlugin }>(`/store/plugins/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  setStorePluginSecret: (id: string, body: { secret: string; secretEnvVar?: string }) =>
    request<{ ok: boolean; plugin: InstalledPlugin }>(`/store/plugins/${encodeURIComponent(id)}/secret`, {
      method: 'PUT',
      body: JSON.stringify(body),
    }),
  clearStorePluginSecret: (id: string) =>
    request<{ ok: boolean; plugin: InstalledPlugin }>(`/store/plugins/${encodeURIComponent(id)}/secret`, {
      method: 'DELETE',
    }),
  deleteStorePlugin: (id: string) =>
    request<{ ok: boolean }>(`/store/plugins/${encodeURIComponent(id)}`, { method: 'DELETE' }),

  /** Asks a reviewer about delivered work once more; the work itself is not done again. */
  takeBack: (runId: string) =>
    request<{ safe: boolean; reason: string | null; branch: string }>(`/runs/${encodeURIComponent(runId)}/take-back`, { method: 'POST' }),
  reviewAgain: (taskId: string) =>
    request<{ ok: boolean }>(`/tasks/${encodeURIComponent(taskId)}/review-again`, { method: 'POST' }),

  searchOfficialMarketplace: (params: { source?: OfficialMarketSource; q?: string; live?: boolean }) => {
    const qs = new URLSearchParams();
    if (params.source) qs.set('source', params.source);
    if (params.q) qs.set('q', params.q);
    if (params.live === false) qs.set('live', 'false');
    return request<{
      source: OfficialMarketSource;
      query: string;
      liveRegistryReachable: boolean;
      items: LiveMarketplaceItem[];
    }>(`/store/marketplace/search?${qs.toString()}`);
  },
  /** Skills in the organization registry: where a Market install lands, unlike the Governor's ingested documents. */
  getRegistrySkills: () => request<Array<{ id: string; slug: string; reviewStatus: string; enabled: boolean }>>('/skills'),
  installMarketplaceSkill: (body: {
    slug: string;
    name: string;
    publisher?: string;
    description?: string;
    tags?: string[];
    rawSkillUrl?: string;
    markdownBody?: string;
  }) =>
    request<{ skill: AgentSkill; fetchedLive: boolean; alreadyInstalled?: boolean }>('/store/marketplace/install-skill', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  getStoreHooks: () => request<{ hooks: KeplerJsonHook[] }>('/store/hooks'),
  createStoreHook: (body: {
    name: string;
    description?: string;
    event: JsonHookEvent;
    matcher?: string;
    actionType: KeplerJsonHook['actionType'];
    targetUrl?: string;
    note?: string;
    enabled?: boolean;
  }) =>
    request<{ hook: KeplerJsonHook }>('/store/hooks', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  updateStoreHook: (
    id: string,
    body: { enabled?: boolean; matcher?: string; note?: string; targetUrl?: string },
  ) =>
    request<{ hook: KeplerJsonHook }>(`/store/hooks/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  deleteStoreHook: (id: string) =>
    request<{ ok: boolean }>(`/store/hooks/${encodeURIComponent(id)}`, { method: 'DELETE' }),

  inspectBrowserUrl: (url: string, options?: { recordSubagent?: boolean }) =>
    request<{
      ok: boolean;
      inspection: LiveBrowserInspectResult;
      chromeMcp: ChromeDevToolsMcpStatus;
      subagentSessionId?: string;
    }>('/browser/inspect', {
      method: 'POST',
      body: JSON.stringify({ url, recordSubagent: options?.recordSubagent !== false }),
    }),
  getChromeMcpStatus: () => request<{ chromeMcp: ChromeDevToolsMcpStatus }>('/browser/chrome-mcp-status'),

  getRepoStudyReports: () => request<{ reports: RepoStudyReportRecord[] }>('/brain/repo-study'),
  runRepoStudy: (body: {
    projectId?: string;
    repositoryId?: string;
    githubUrl?: string;
    autoIngestToBrain?: boolean;
    deepAiAnalysis?: boolean;
  }) =>
    request<{ report: RepoStudyReportRecord; ingestedMemories: MemoryEntry[] }>('/brain/repo-study', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  ingestRepoStudyInsights: (reportId: string, insightIds?: string[]) =>
    request<{ report: RepoStudyReportRecord; ingestedMemories: MemoryEntry[] }>(
      `/brain/repo-study/${encodeURIComponent(reportId)}/ingest`,
      { method: 'POST', body: JSON.stringify({ insightIds }) },
    ),
  deleteRepoStudyReport: (reportId: string) =>
    request<{ ok: boolean }>(`/brain/repo-study/${encodeURIComponent(reportId)}`, { method: 'DELETE' }),
};

export interface ClientBrainToolTrace {
  id: string;
  tool: string;
  label: string;
  status: 'running' | 'ok' | 'error';
  durationMs?: number;
  summary: string;
  detail?: string;
}

export interface ClientBrainDiffHunk {
  id: string;
  filePath: string;
  summary: string;
  before: string;
  after: string;
  status: 'pending' | 'accepted' | 'rejected';
  checkpointId?: string;
}

export interface ClientSessionTelemetry {
  sessionId: string;
  turnCount: number;
  toolCallCount: number;
  totalInputTokens: number;
  totalOutputTokens: number;
  totalDurationMs: number;
  providers: string[];
  estimatedCostUsd: number;
}

export interface ClientBrainArtifact {
  id: string;
  kind: 'plan' | 'diff' | 'walkthrough' | 'action';
  title: string;
  summary: string;
  /** For `action`: the position of the change in the answer, and where it stands. */
  actionIndex?: number;
  actionState?: 'pending' | 'done' | 'failed' | 'dropped' | 'expired';
  orders?: string[];
  /** The tasks the engine already started for this plan, when it did not wait for a click. */
  tasks?: Array<{ taskId: string; title: string }>;
  /** The run those tasks belong to: the thread follows its events after the turn ends. */
  runId?: string;
  steps?: Array<{
    id: string;
    title: string;
    verticalCode?: string;
    cliId?: string;
    comment?: string;
    status: 'pending' | 'approved' | 'running' | 'done' | 'rejected';
  }>;
  diffs?: ClientBrainDiffHunk[];
}

export interface ClientBrainTurnMetrics {
  durationMs?: number;
  inputTokens?: number;
  outputTokens?: number;
  provider?: string;
  toolRounds?: number;
}

export interface ClientBrainCheckpoint {
  id: string;
  sessionId: string;
  turnId?: string;
  projectId?: string;
  label: string;
  files: Array<{ filePath: string; existed: boolean; content: string; afterSha256?: string }>;
  createdAt: string;
}

export interface ClientBrainSessionSummary {
  sessionId: string;
  lastTurnAt: string;
  turnCount: number;
  preview: string;
  title?: string;
  pinned: boolean;
  projectId?: string;
  /** An answer is being written in it now. */
  running?: boolean;
}

export interface ClientGitWorktree {
  path: string;
  head: string;
  branch: string;
  isMain: boolean;
  isKeplerManaged: boolean;
}

/** What the model was given for one answer: names and sizes, never the text. */
export interface ClientTurnContext {
  parts: Array<{ name: string; chars: number }>;
  /** `title` is absent for a note of the owner's private Brain. */
  notes: Array<{ scope: string; kind: string; title?: string }>;
  historyTurns: number;
}

export interface ClientRichBrainTurn {
  id: string;
  sessionId: string;
  projectId?: string;
  role: 'user' | 'assistant';
  content: string;
  thinking?: string;
  toolCalls: ClientBrainToolTrace[];
  artifacts: ClientBrainArtifact[];
  model?: string;
  verticalId?: string;
  attachments?: Array<{ name: string; mimeType: string; sizeBytes: number; url?: string }>;
  metrics?: ClientBrainTurnMetrics;
  context?: ClientTurnContext;
  /** Where an answer stands on the server; `error` says why it failed. */
  state?: 'running' | 'done' | 'stopped' | 'failed';
  error?: string;
  /** Whether a window, here or on another device, took or made the changes to the app of this answer. */
  appChanges?: 'taken' | 'done';
  createdAt: string;
}

export interface ClientBrainAttachment {
  name: string;
  mimeType: string;
  dataBase64: string;
  sizeBytes: number;
}

export interface StreamBrainDispatch {
  turnId: string;
  runId: string | null;
  tasks: Array<{ taskId: string; title: string; agent: string }>;
}

export interface StreamBrainHandlers {
  onStart?: (data: { userTurnId: string; assistantTurnId: string; sessionId: string }) => void;
  onThinking?: (text: string) => void;
  onToolCall?: (trace: ClientBrainToolTrace) => void;
  onSwarmSubagent?: (subagent: SwarmSubagentProgress) => void;
  onSwarmMessage?: (message: SwarmBoardMessage) => void;
  onDelta?: (text: string) => void;
  onArtifact?: (artifact: ClientBrainArtifact) => void;
  onDispatch?: (dispatch: StreamBrainDispatch) => void;
  onDone?: (turn: ClientRichBrainTurn) => void;
  onError?: (error: string) => void;
}

/** Narrows the task entries of a `dispatch` frame, skipping anything that is not an object. */
function dispatchTasks(raw: unknown): Array<{ taskId: string; title: string; agent: string }> {
  if (!Array.isArray(raw)) return [];
  const tasks: Array<{ taskId: string; title: string; agent: string }> = [];
  for (const item of raw) {
    if (typeof item !== 'object' || item === null) continue;
    const entry = item as Record<string, unknown>;
    const taskId =
      typeof entry.taskId === 'string'
        ? entry.taskId
        : typeof entry.task_id === 'string'
          ? entry.task_id
          : typeof entry.id === 'string'
            ? entry.id
            : '';
    tasks.push({
      taskId,
      title: typeof entry.title === 'string' ? entry.title : '',
      agent: typeof entry.agent === 'string' ? entry.agent : '',
    });
  }
  return tasks;
}

/** Feeds SSE text in arbitrary pieces and calls `onFrame` once per complete `event:`/`data:` block. */
function makeSseParser(onFrame: (event: string, data: string) => void): (chunk: string) => void {
  let buffer = '';
  return (chunk: string) => {
    buffer += chunk;
    let sepIdx: number;
    while ((sepIdx = buffer.indexOf('\n\n')) !== -1) {
      const rawBlock = buffer.slice(0, sepIdx);
      buffer = buffer.slice(sepIdx + 2);
      let eventName = 'message';
      const dataLines: string[] = [];
      for (const line of rawBlock.split('\n')) {
        if (line.startsWith(':')) continue;
        if (line.startsWith('event:')) eventName = line.slice(6).trim();
        else if (line.startsWith('data:')) dataLines.push(line.slice(5).trim());
      }
      if (dataLines.length > 0) {
        onFrame(eventName, dataLines.join('\n'));
      }
    }
  };
}

async function readSseStream(
  response: Response,
  onFrame: (event: string, data: string) => void,
): Promise<void> {
  if (!response.body) return;
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  const feed = makeSseParser(onFrame);

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    feed(decoder.decode(value, { stream: true }));
  }
}

/** The message behind a failed stream: the server's `error` field when it sent one. */
function describeFailure(status: number, text: string): string {
  let msg = text || `Stream failed (HTTP ${status})`;
  try {
    const parsed = JSON.parse(text) as { error?: string };
    if (parsed.error) msg = parsed.error;
  } catch {
    // Keep raw text
  }
  return msg;
}

export async function streamBrainTurn(
  body: {
    sessionId: string;
    prompt: string;
    projectId?: string;
    repositoryId?: string;
    verticalId?: string;
    agentId?: string;
    cliId?: string;
    modelId?: string;
    effort?: string;
    routeId?: string;
    activeSkillSlugs?: string[];
    activeMcpIds?: string[];
    activePluginIds?: string[];
    includeBestPractices?: boolean;
    mode?: 'plan' | 'execute';
    swarmReview?: boolean;
    swarmMode?: boolean;
    /** Talk to the chosen CLI itself, with its own tools in a worktree (Claude Code for now). */
    direct?: boolean;
    attachments?: ClientBrainAttachment[];
  },
  handlers: StreamBrainHandlers,
  signal?: AbortSignal,
): Promise<void> {
  const headers: Record<string, string> = {
    'Content-Type': 'application/json',
    'X-Kepler-Client': '1',
  };
  if (memoryToken) headers.Authorization = `Bearer ${memoryToken}`;

  /** One SSE frame, whichever transport delivered it. */
  const handleFrame = (event: string, data: string): void => {
    try {
      const parsed = JSON.parse(data) as Record<string, unknown>;
      if (event === 'turn_start') {
        handlers.onStart?.(parsed as { userTurnId: string; assistantTurnId: string; sessionId: string });
      } else if (event === 'thinking' && typeof parsed.text === 'string') {
        handlers.onThinking?.(parsed.text);
      } else if (event === 'tool_call') {
        handlers.onToolCall?.(parsed as unknown as ClientBrainToolTrace);
      } else if (event === 'swarm_subagent') {
        handlers.onSwarmSubagent?.(parsed as unknown as SwarmSubagentProgress);
      } else if (event === 'swarm_message') {
        handlers.onSwarmMessage?.(parsed as unknown as SwarmBoardMessage);
      } else if (event === 'delta' && typeof parsed.text === 'string') {
        handlers.onDelta?.(parsed.text);
      } else if (event === 'artifact') {
        handlers.onArtifact?.(parsed as unknown as ClientBrainArtifact);
      } else if (event === 'dispatch' && handlers.onDispatch) {
        const tasks = dispatchTasks(parsed.tasks);
        handlers.onDispatch({
          turnId: typeof parsed.turn_id === 'string' ? parsed.turn_id : '',
          runId: typeof parsed.run_id === 'string' ? parsed.run_id : null,
          tasks,
        });
      } else if (event === 'done' && parsed.turn) {
        handlers.onDone?.(parsed.turn as ClientRichBrainTurn);
      } else if (event === 'error' && typeof parsed.error === 'string') {
        handlers.onError?.(parsed.error);
      }
    } catch {
      // Ignore malformed SSE frame
    }
  };

  // In the desktop app a relative fetch goes to app://kepler, which serves no API: the stream has to take the
  // same authenticated bridge as every other call, and the main process forwards its chunks as they arrive.
  const desktopStream = window.kepler?.streamCommandCenter;
  if (desktopStream) {
    const id = `brain-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
    const feed = makeSseParser(handleFrame);
    let failure: string | null = null;
    try {
      await desktopStream(
        {
          id,
          path: '/brain/stream',
          method: 'POST',
          authorization: headers.Authorization ?? null,
          body: JSON.stringify(body),
        },
        (event) => {
          if (event.chunk) feed(event.chunk);
          else if (event.error) failure = event.error;
          else if (typeof event.status === 'number' && typeof event.text === 'string') {
            failure = describeFailure(event.status, event.text);
          }
        },
      );
    } catch (error) {
      if (!signal?.aborted) failure ??= error instanceof Error ? error.message : String(error);
    }
    if (failure) handlers.onError?.(failure);
    return;
  }

  const response = await fetch('/api/v1/brain/stream', {
    method: 'POST',
    headers,
    credentials: 'same-origin',
    body: JSON.stringify(body),
    signal,
  });

  if (!response.ok) {
    const text = await response.text().catch(() => response.statusText);
    handlers.onError?.(describeFailure(response.status, text));
    return;
  }

  await readSseStream(response, handleFrame);
}

/**
 * Follows one run's own events. The Orchestrator turn ends when the plan is dispatched; the workers
 * keep going, and this is how the thread learns what each of them did.
 */
export async function streamRunEvents(
  runId: string,
  handlers: {
    onEvent?: (event: RunStreamEvent) => void;
    onError?: (message: string) => void;
    onEnd?: () => void;
  },
  signal?: AbortSignal,
): Promise<void> {
  if (!runId) return;
  const authorization = memoryToken ? `Bearer ${memoryToken}` : null;
  let since = 0;
  let failure: string | null = null;

  const handle = (_event: string, data: string): void => {
    try {
      const parsed = JSON.parse(data) as RunStreamEvent;
      if (typeof parsed.id === 'number' && parsed.id > since) since = parsed.id;
      handlers.onEvent?.(parsed);
    } catch {
      // A malformed row is skipped: the next one still reaches the thread.
    }
  };

  const desktopStream = window.kepler?.streamCommandCenter;
  if (desktopStream) {
    if (signal?.aborted) return;
    const id = `run-${runId}-${Date.now().toString(36)}`;
    const feed = makeSseParser(handle);
    // The card closes when the run ends or the page changes: stop the bridge, not only the waiting.
    const cancel = (): void => window.kepler?.cancelCommandCenterStream?.(id);
    signal?.addEventListener('abort', cancel, { once: true });
    try {
      await desktopStream(
        { id, path: `/runs/${runId}/events`, method: 'GET', authorization },
        (event) => {
          if (event.chunk) feed(event.chunk);
          else if (event.error) failure = event.error;
          else if (typeof event.status === 'number' && typeof event.text === 'string') {
            failure = describeFailure(event.status, event.text);
          }
        },
      );
    } catch (error) {
      if (!signal?.aborted) failure ??= error instanceof Error ? error.message : String(error);
    } finally {
      signal?.removeEventListener('abort', cancel);
    }
    if (signal?.aborted) return;
    if (failure) handlers.onError?.(failure);
    else handlers.onEnd?.();
    return;
  }

  let response: Response;
  try {
    response = await fetch(`/api/v1/runs/${encodeURIComponent(runId)}/events?since=${since}`, {
      method: 'GET',
      headers: { Accept: 'text/event-stream', ...(authorization ? { Authorization: authorization } : {}) },
      credentials: 'same-origin',
      signal,
    });
  } catch (error) {
    if (signal?.aborted) return;
    handlers.onError?.(error instanceof Error ? error.message : String(error));
    return;
  }

  if (!response.ok) {
    const text = await response.text().catch(() => response.statusText);
    handlers.onError?.(describeFailure(response.status, text));
    return;
  }

  try {
    await readSseStream(response, handle);
    handlers.onEnd?.();
  } catch (error) {
    // Closing the card aborts the stream: that is the caller's intent, not a failure to report.
    if (signal?.aborted) return;
    handlers.onError?.(error instanceof Error ? error.message : String(error));
  }
}

export function connectRealtimeStream(
  onEvent: (event: { id: string; type: string; timestamp: string; scope?: string; detail?: { action?: string } }) => void,
  onStatus?: (status: RealtimeStatus) => void,
): () => void {
  let disposed = false;
  let controller: AbortController | null = null;
  let desktopId: string | null = null;
  let retryDelay = 1500;
  let timer: ReturnType<typeof setTimeout> | null = null;
  let status = INITIAL_REALTIME_STATUS;
  const emit = (event: Parameters<typeof reduceRealtime>[1]): void => {
    status = reduceRealtime(status, event);
    onStatus?.(status);
  };

  const handle = (_event: string, data: string): void => {
    try {
      const parsed = JSON.parse(data) as { id: string; type: string; timestamp: string; scope?: string };
      if (parsed?.type) onEvent(parsed);
    } catch {
      // Ignore invalid JSON
    }
  };

  const connect = async () => {
    if (disposed) return;
    emit({ type: 'connect' });
    controller = new AbortController();
    const headers: Record<string, string> = { 'X-Kepler-Client': '1' };
    if (memoryToken) headers.Authorization = `Bearer ${memoryToken}`;
    const desktopStream = window.kepler?.streamCommandCenter;
    try {
      if (desktopStream) {
        // Same reason as the brain stream: a relative fetch in the app asks app://kepler, not the workspace.
        desktopId = `events-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
        emit({ type: 'open' });
        const feed = makeSseParser(handle);
        await desktopStream(
          { id: desktopId, path: '/events/stream', method: 'GET', authorization: headers.Authorization ?? null },
          (event) => {
            if (event.chunk) feed(event.chunk);
          },
        );
        if (disposed) return;
        throw new Error('The events stream closed');
      }
      const res = await fetch('/api/v1/events/stream', {
        headers,
        credentials: 'same-origin',
        signal: controller.signal,
      });
      if (!res.ok) throw new Error(`SSE HTTP ${res.status}`);
      retryDelay = 1500;
      emit({ type: 'open' });
      await readSseStream(res, handle);
    } catch (err) {
      emit({ type: 'error', message: err instanceof Error ? err.message : undefined });
    }
    if (!disposed) {
      emit({ type: 'retry' });
      timer = setTimeout(() => void connect(), retryDelay);
      retryDelay = Math.min(15_000, Math.round(retryDelay * 1.6));
    }
  };

  void connect();
  return () => {
    disposed = true;
    emit({ type: 'close' });
    if (timer) clearTimeout(timer);
    controller?.abort();
    if (desktopId) window.kepler?.cancelCommandCenterStream?.(desktopId);
  };
}

export function connectWebPtyStream(
  sessionId: string,
  handlers: {
    onReady?: (info: { id: string; cwdLabel: string; mode: string }) => void;
    onData?: (chunk: string) => void;
    onExit?: (exitCode: number) => void;
    onError?: (err: string) => void;
  },
): () => void {
  const controller = new AbortController();
  const headers: Record<string, string> = { 'X-Kepler-Client': '1' };
  if (memoryToken) headers.Authorization = `Bearer ${memoryToken}`;
  const streamId = `pty-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;

  const handle = (event: string, data: string): void => {
    try {
      const parsed = JSON.parse(data) as Record<string, unknown>;
      if (event === 'ready') {
        handlers.onReady?.({
          id: String(parsed.id ?? sessionId),
          cwdLabel: String(parsed.cwdLabel ?? ''),
          mode: String(parsed.mode ?? 'shell'),
        });
      } else if (event === 'data' && typeof parsed.chunk === 'string') {
        handlers.onData?.(parsed.chunk);
      } else if (event === 'exit') {
        handlers.onExit?.(Number(parsed.exitCode ?? 0));
      }
    } catch {
      // Ignore malformed frame
    }
  };

  void (async () => {
    try {
      const desktopStream = window.kepler?.streamCommandCenter;
      if (desktopStream) {
        const feed = makeSseParser(handle);
        await desktopStream(
          {
            id: streamId,
            path: `/workspace/pty/sessions/${encodeURIComponent(sessionId)}/stream`,
            method: 'GET',
            authorization: headers.Authorization ?? null,
          },
          (event) => {
            if (event.chunk) feed(event.chunk);
            else if (event.error) handlers.onError?.(event.error);
            else if (typeof event.status === 'number' && event.status !== 0) {
              handlers.onError?.(`Terminal stream error (HTTP ${event.status})`);
            }
          },
        );
        return;
      }
      const res = await fetch(`/api/v1/workspace/pty/sessions/${encodeURIComponent(sessionId)}/stream`, {
        headers,
        credentials: 'same-origin',
        signal: controller.signal,
      });
      if (!res.ok) {
        handlers.onError?.(`Terminal stream error (HTTP ${res.status})`);
        return;
      }
      await readSseStream(res, handle);
    } catch {
      // Closed or aborted
    }
  })();

  return () => {
    controller.abort();
    window.kepler?.cancelCommandCenterStream?.(streamId);
  };
}

/** Looks at a terminal: what it printed so far, then what it prints. Closing the view leaves it running. */
export function connectWebPty(sessionId: string, handlers: Parameters<typeof connectWebPtyStream>[1]): { sendInput: (data: string) => void; resize: (cols: number, rows: number) => void; close: () => void } {
  let closed = false;
  let pendingInput = '';
  let writing: Promise<void> | null = null;
  const flushInput = async (): Promise<void> => {
    while (pendingInput) {
      const chunk = pendingInput.slice(0, 4096);
      pendingInput = pendingInput.slice(chunk.length);
      await api.writeWebPtyInput(sessionId, chunk).catch(() => undefined);
    }
    writing = null;
  };
  const stopReading = connectWebPtyStream(sessionId, handlers);

  return {
    sendInput: (data) => {
      if (closed) return;
      // One request at a time: keys sent in parallel arrive in another order. What is typed meanwhile goes together.
      pendingInput += data;
      writing ??= flushInput();
    },
    resize: (cols, rows) => {
      if (!closed) void api.resizeWebPtySession(sessionId, cols, rows).catch(() => undefined);
    },
    close: () => {
      closed = true;
      stopReading();
    },
  };
}
