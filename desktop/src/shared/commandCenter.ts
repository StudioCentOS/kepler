// Canonical shared domain types for Kepler (AutCir / EROS Command Center).

export type Role =
  | 'owner'
  | 'admin'
  | 'tech_lead'
  | 'developer'
  | 'devops'
  | 'reviewer'
  | 'observer';

export type Permission =
  | 'read'
  | 'projects:write'
  | 'repos:write'
  | 'repos:sync'
  | 'tasks:write'
  | 'runs:manage'
  | 'approvals:request'
  | 'approvals:decide'
  | 'incidents:write'
  | 'docs:write'
  | 'integrations:write'
  | 'governance:write'
  | 'audit:read';

export type RiskLevel = 'low' | 'medium' | 'high' | 'critical';

export interface Organization {
  id: string;
  name: string;
  slug: string;
  createdAt: string;
  updatedAt?: string;
}

export interface Team {
  id: string;
  organizationId: string;
  name: string;
  slug: string;
  description: string;
  memberIds: string[];
  createdAt: string;
}

export type TeamMemberRole = 'coordinator' | 'worker' | 'reviewer' | 'monitor';

export interface TeamMember {
  agent_id: string;
  role: TeamMemberRole;
  vertical: string;
  budget_limit_cents: number | null;
}

export interface TeamAssignableAgent {
  id: string;
  name: string;
  runtime: string;
  model?: string | null;
  enabled: boolean;
  project_id?: string | null;
  slug?: string | null;
  /** The instructions the agent receives with every order. */
  system_prompt?: string;
  assigned_skill_slugs?: string[];
  assigned_plugin_ids?: string[];
  assigned_mcp_server_ids?: string[];
}

export interface ProjectTeam {
  id: string;
  project_id: string;
  current_version: number;
}

export interface TeamView {
  team: ProjectTeam;
  members: TeamMember[];
  /** Agents registered in the Rust control plane and eligible for this project's roster. */
  available_agents?: TeamAssignableAgent[];
}

export interface TeamInvite {
  id: string;
  organizationId?: string;
  email: string;
  role: Role;
  invitedByUserId: string;
  invitedByEmail: string;
  status: 'pending' | 'accepted' | 'revoked' | 'expired';
  createdAt: string;
  expiresAt: string;
  acceptedAt?: string;
}

export interface UserPublic {
  id: string;
  organizationId: string;
  email: string;
  name: string;
  role: Role;
  teamIds: string[];
  status: 'active' | 'invited' | 'suspended';
  createdAt: string;
  lastLoginAt?: string;
}

export interface OidcProviderPublic {
  id: 'github' | 'google' | 'okta';
  label: string;
  name?: string;
  configured: boolean;
  issuerUrl?: string;
  clientId?: string;
}

export interface AuthStatus {
  claimed: boolean;
  organizationName: string;
  authenticated?: boolean;
  user?: UserPublic;
  oidcProviders?: OidcProviderPublic[];
  passcodeEnabled?: boolean;
  /** The server accepts new accounts (each one opens its own organization) even though it has an owner. */
  signupOpen?: boolean;
  erosConfigured: boolean;
  ephemeralEncryptionKey?: boolean;
  desktopAutoAuth?: boolean;
}

export interface GoogleSignInConfig {
  enabled: boolean;
  clientId?: string;
  projectId?: string;
  apiKey?: string;
  authDomain?: string;
}

export interface Project {
  id: string;
  organizationId: string;
  key: string;
  name: string;
  description: string;
  status: 'active' | 'paused' | 'archived';
  environment: 'production' | 'staging' | 'development';
  /** Where accepted work is saved and pushed. Nothing means `dev`, where there is one. */
  workBranch?: string | null;
  /** The machine where checks that compile Rust run, as ssh names it; nothing means this computer. */
  buildHost?: string | null;
  ownerId: string;
  memberIds: string[];
  repositoryIds?: string[];
  createdAt: string;
  updatedAt: string;
}

export interface GitBranchSummary {
  name: string;
  sha: string;
  protected: boolean;
}

export interface GitCommitSummary {
  sha: string;
  message: string;
  author: string;
  date: string;
  url?: string;
}

export interface GitPullRequestSummary {
  number: number;
  title: string;
  state: 'open' | 'closed' | 'merged';
  draft: boolean;
  author: string;
  headRef: string;
  baseRef: string;
  reviewState?: string;
  url: string;
  updatedAt: string;
}

export interface GitIssueSummary {
  number: number;
  title: string;
  state: 'open' | 'closed' | string;
  author: string;
  labels: string[];
  url: string;
  updatedAt: string;
}

export interface GitWorkflowRunSummary {
  id: number;
  name: string;
  status: string;
  conclusion: string | null;
  branch: string;
  commitSha: string;
  updatedAt: string;
  url: string;
}

export interface GitReleaseSummary {
  id: number;
  tagName: string;
  name: string;
  draft: boolean;
  prerelease: boolean;
  publishedAt: string | null;
  url: string;
}

export interface RepositorySnapshot {
  description?: string;
  language?: string | null;
  pushedAt?: string | null;
  stars: number;
  openIssuesCount: number;
  branches: GitBranchSummary[];
  recentCommits: GitCommitSummary[];
  pullRequests: GitPullRequestSummary[];
  issues: GitIssueSummary[];
  workflowRuns: GitWorkflowRunSummary[];
  releases: GitReleaseSummary[];
}

export interface Repository {
  id: string;
  projectId: string;
  provider: 'github' | 'local';
  owner: string;
  name: string;
  fullName: string;
  defaultBranch: string;
  visibility: 'public' | 'private';
  url: string;
  localPath?: string;
  syncStatus: 'idle' | 'syncing' | 'synced' | 'error';
  lastSyncedAt?: string;
  lastSyncError?: string;
  rateLimitRemaining?: number;
  indexStatus?: IndexStatus;
  lastIndexedAt?: string;
  indexedCommitSha?: string;
  snapshot: RepositorySnapshot | null;
  createdAt: string;
  updatedAt: string;
}

export type TaskStatus = 'backlog' | 'todo' | 'in_progress' | 'in_review' | 'blocked' | 'done';
export type TaskPriority = 'critical' | 'high' | 'medium' | 'low';

export type EvidenceKind =
  | 'test_run'
  | 'pr'
  | 'commit'
  | 'ci_workflow'
  | 'security_scan'
  | 'audit_log'
  | 'document'
  | 'manual_verification'
  | 'github_pr'
  | 'github_commit'
  | 'ci_run'
  | 'test_log'
  | 'diff_patch'
  | 'doc_link'
  | 'run_output'
  | 'screenshot'
  | 'benchmark'
  | 'command_output';

export interface EvidenceReference {
  id: string;
  kind: EvidenceKind;
  title: string;
  url?: string;
  summary: string;
  commitSha?: string;
  verifiedBy?: string;
  verifiedAt?: string;
  runId?: string;
  createdAt?: string;
  createdBy?: string;
}

export interface HandoffMessage {
  id: string;
  projectId: string;
  taskId?: string;
  fromSessionId?: string;
  fromAgentId?: string;
  toSessionId?: string;
  toAgentId?: string;
  toRole?: string;
  subject: string;
  body: string;
  createdAt: string;
  readAt?: string;
}

export type GoalStatus = 'open' | 'done' | 'dropped';

/** An outcome a project works toward; cards link to it with `goalId`. */
export interface Goal {
  id: string;
  projectId: string;
  title: string;
  description: string;
  status: GoalStatus;
  dueDate?: string;
  /** Counted by the server; the board recounts from its own cards so it is never stale. */
  cardCount: number;
  doneCount: number;
  createdAt: string;
  updatedAt: string;
}

export interface Task {
  id: string;
  key: string;
  title: string;
  description: string;
  projectId: string;
  repositoryId?: string;
  verticalId?: string;
  planId?: string;
  /** The goal of the same project this card works toward. */
  goalId?: string;
  /** The card this one sits under; absent for a root. Any depth. */
  parentId?: string;
  /** Order among the cards that share a parent, ascending. */
  position?: number;
  status: TaskStatus;
  priority: TaskPriority;
  assigneeUserId?: string;
  assigneeAgentId?: string;
  dependencyTaskIds: string[];
  blockedReason?: string;
  blockedBy?: string;
  dueDate?: string;
  linkedPrUrl?: string;
  linkedRunIds: string[];
  /** Set on cards created from a plan launch: the worker task they follow. */
  controlPlaneTaskId?: string;
  /** The specialist the dispatcher gave the work to. */
  workerName?: string;
  /** Set when a routine launched the work: routines do not react to their own cards. */
  routineId?: string;
  evidence: string[];
  events: Array<{
    id: string;
    timestamp: string;
    actor: string;
    summary: string;
    type?: string;
    message?: string;
  }>;
  createdBy: string;
  createdAt: string;
  updatedAt: string;
}

export type AgentType = 'coding' | 'devops' | 'review' | 'mcp' | 'orchestrator';
export type AgentProvider = 'openhands' | 'eros' | 'mcp' | 'claude_code' | 'codex' | 'herdr';

export interface Agent {
  id: string;
  name: string;
  type: AgentType;
  provider: AgentProvider;
  adapterStatus: 'connected' | 'unconfigured' | 'unverified' | 'error' | 'not_implemented';
  model: string;
  capabilities: string[];
  supportedTools: string[];
  assignedVerticalIds: string[];
  assignedSkillSlugs?: string[];
  assignedMcpServerIds?: string[];
  assignedPluginIds?: string[];
  preferredCliId?: string;
  maxConcurrentRuns?: number;
  maxCostPerRunUsd?: number;
  systemPrompt?: string;
  projectPermissions: string[];
  repositoryPermissions: string[];
  availability: 'available' | 'busy' | 'degraded' | 'offline' | 'not_implemented';
  status: 'idle' | 'running' | 'awaiting_approval' | 'error' | 'offline';
  assignedProjectId?: string;
  assignedTaskId?: string;
  currentRunId?: string;
  endpointUrl?: string;
  lastActivityAt?: string;
  lastError?: string;
  totalCostUsd: number;
  totalRuns: number;
  usage: {
    totalTokens: number;
    totalInputTokens: number;
    totalOutputTokens: number;
    estimatedCostUsd?: number;
  };
  verticalIds?: string[];
  createdAt?: string;
  updatedAt: string;
}

/** The single agent DTO returned by /api/v1/agents (Rust AgentRegistration, snake_case). */
export interface AgentRegistration {
  id: string;
  organization_id: string;
  project_id: string | null;
  name: string;
  slug: string | null;
  system_prompt: string;
  runtime: string;
  command: string;
  args: string[];
  env: Record<string, string>;
  allowed_tools: string[];
  disallowed_tools: string[];
  model: string | null;
  enabled: boolean;
  assigned_vertical_ids: string[];
  assigned_skill_slugs: string[];
  assigned_mcp_server_ids: string[];
  assigned_plugin_ids: string[];
  preferred_cli_id: string | null;
  max_concurrent_runs: number;
  max_cost_per_run_usd: number;
  project_permissions: string[];
  created_at: string;
  updated_at: string;
}

export type RunStatus = 'queued' | 'running' | 'awaiting_approval' | 'succeeded' | 'failed' | 'stopped';

export interface AgentRun {
  id: string;
  externalRunId?: string;
  projectId?: string;
  repositoryId?: string;
  branch?: string;
  agentId: string;
  taskId?: string;
  provider: AgentProvider;
  status: RunStatus;
  /** Succeeded, with work that no check looks at. */
  unproven?: boolean;
  summary: string;
  prompt?: string;
  startedAt: string;
  endedAt?: string;
  durationMs?: number;
  costUsd: number;
  prUrl?: string;
  workspaceUrl?: string;
  events: Array<{
    id?: string;
    timestamp: string;
    level: 'info' | 'warn' | 'error';
    message: string;
    step?: string;
  }>;
  logs: string[];
  evidence: EvidenceReference[];
  triggeredBy: string;
}

export type ApprovalType =
  | 'plan'
  | 'pull_request'
  | 'critical_file_edit'
  | 'deployment'
  | 'access_change'
  | 'policy_change';

export interface Approval {
  id: string;
  type: ApprovalType;
  title: string;
  requesterName: string;
  requesterType: 'user' | 'agent';
  requesterUserId?: string;
  projectId?: string;
  repositoryId?: string;
  runId?: string;
  taskId?: string;
  planId?: string;
  decisionId?: string;
  resource: string;
  riskLevel: RiskLevel;
  context: string;
  rationale: string;
  evidence: string[];
  deadline?: string;
  status: 'pending' | 'approved' | 'rejected' | 'expired';
  decidedByUserId?: string;
  decidedByName?: string;
  decisionNote?: string;
  decidedAt?: string;
  createdAt: string;
}

export type IncidentSeverity = 'sev1' | 'sev2' | 'sev3' | 'sev4';
export type IncidentStatus = 'open' | 'investigating' | 'mitigated' | 'resolved';

export interface Incident {
  id: string;
  title: string;
  severity: IncidentSeverity;
  status: IncidentStatus;
  projectId?: string;
  repositoryId?: string;
  commanderUserId?: string;
  summary: string;
  impact: string;
  timeline: Array<{
    id: string;
    timestamp: string;
    actor: string;
    note: string;
    message?: string;
  }>;
  createdAt: string;
  updatedAt: string;
  resolvedAt?: string;
}

export type DocumentCategory = 'adr' | 'runbook' | 'incident_report' | 'deployment_notes' | 'checklist';
export type DocumentSourceOfTruth = 'eros' | 'repository' | 'local';

export interface KnowledgeDocument {
  id: string;
  title: string;
  category: DocumentCategory;
  sourceOfTruth: DocumentSourceOfTruth;
  sourceUrl?: string;
  projectId?: string;
  repositoryId?: string;
  linkedTaskIds: string[];
  contentMarkdown: string;
  authorName: string;
  updatedByName: string;
  createdAt: string;
  updatedAt: string;
}

export interface TeamNotification {
  id: string;
  source: 'github' | 'cicd' | 'agent' | 'eros' | 'incident' | 'approval' | 'system';
  severity: 'info' | 'warning' | 'critical';
  title: string;
  body: string;
  projectId?: string;
  entityType?: string;
  entityId?: string;
  assignedUserId?: string;
  mentionedUserIds: string[];
  read: boolean;
  archived: boolean;
  createdAt: string;
}

export interface GovernancePolicy {
  id: string;
  name: string;
  category: string;
  enforcement: 'enforce' | 'audit' | 'disabled';
  description: string;
  requireApprovalFor: ApprovalType[];
  updatedBy: string;
  updatedAt: string;
}

export interface BudgetLimit {
  id: string;
  scope: 'organization' | 'project' | 'agent';
  scopeId?: string;
  scopeName: string;
  monthlyLimitUsd: number;
  spentUsd: number;
  alertThresholdPct: number;
  status: 'healthy' | 'warning' | 'exceeded';
  updatedAt: string;
}

export type IntegrationId =
  | 'eros'
  | 'github'
  | 'openhands'
  | 'herdr'
  | 'mcp'
  | 'claude_code'
  | 'codex'
  | 'slack'
  | 'monitoring';

export type IntegrationStatus = 'connected' | 'unconfigured' | 'unverified' | 'error' | 'not_implemented';

export interface IntegrationPublic {
  id: IntegrationId;
  name: string;
  tier: 'P0' | 'P1' | 'P2';
  description: string;
  status: IntegrationStatus;
  endpointUrl?: string;
  hasSecret: boolean;
  secretSource?: 'vault' | 'env' | 'none';
  lastCheckedAt?: string;
  lastLatencyMs?: number;
  lastError?: string;
  capabilities: string[];
  discoveredTools?: string[];
  rateLimitRemaining?: number;
}

export interface AuditEvent {
  id: string;
  timestamp: string;
  actorUserId: string;
  actorEmail: string;
  actorRole: Role | 'system';
  action: string;
  resourceType: string;
  resourceId?: string;
  outcome: 'success' | 'denied' | 'error';
  details: string;
  prevHash?: string;
  entryHash: string;
}

export interface AuditVerifyResult {
  valid: boolean;
  totalEvents: number;
  checkedEvents?: number;
  brokenAtId?: string;
  reason?: string;
}


// ============================================================================
// Brain, Verticals, Orchestration & Memory
// ============================================================================

export type OrchestrationMode =
  | 'system1_direct'
  | 'system2_coordinated'
  | 'system3_supervised'
  | 'advisory'
  | 'assisted'
  | 'supervised_autonomous'
  | 'autonomous';

export type BrainWorkflowStage =
  | 'intake'
  | 'routing'
  | 'context_assembly'
  | 'planning'
  | 'approval'
  | 'policy_gate'
  | 'execution'
  | 'executing'
  | 'review'
  | 'reviewing'
  | 'completion'
  | 'completed'
  | 'blocked'
  | 'failed'
  | 'cancelled'
  | 'awaiting_approval';

export interface EngineeringVertical {
  id: string;
  code: string;
  name: string;
  mission: string;
  status: 'active' | 'paused';
  isCore: boolean;
  canBlockHighRisk: boolean;
  capabilities: Array<{
    id: string;
    name: string;
    description: string;
  }>;
  operatingInstructions: string;
  authorizedTools: string[];
  accessibleRepositoryIds: string[];
  configuredModelRouteIds: string[];
  operationalLimits: {
    maxConcurrentRuns: number;
    maxCostPerRunUsd: number;
    requireReviewOnDiff: boolean;
    allowProductionMutation: boolean;
  };
  completionCriteria: string[];
  escalationRules: string[];
  routingKeywords: string[];
  skillSlugs?: string[];
  assignedSkillSlugs?: string[];
  assignedMcpServerIds?: string[];
  assignedPluginIds?: string[];
  createdAt: string;
  updatedAt: string;
}

export interface BrainMessage {
  id: string;
  role: 'user' | 'brain' | 'system' | 'vertical';
  author?: string;
  authorName: string;
  content: string;
  verticalId?: string;
  planId?: string;
  involvedVerticalIds?: string[];
  mode?: OrchestrationMode;
  stage?: BrainWorkflowStage;
  events?: BrainEvent[];
  timestamp?: string;
  createdAt: string;
  artifacts?: CollaborationArtifact[];
}

export interface BrainEvent {
  id: string;
  timestamp: string;
  stepNumber?: number;
  stage: BrainWorkflowStage;
  status: 'completed' | 'warning' | 'error' | 'pending' | 'running' | 'blocked' | 'active';
  title?: string;
  detail?: string;
  type?: string;
  message?: string;
  verticalId?: string;
  agentId?: string;
  stepId?: string;
  actor?: string;
}

export type CollaborationArtifactKind =
  | 'handoff'
  | 'finding'
  | 'architecture_decision'
  | 'code_change'
  | 'evidence'
  | 'review_comment'
  | 'dependency_update'
  | 'completion_report'
  | 'architecture_proposal'
  | 'execution_plan'
  | 'code_diff'
  | 'review_report'
  | 'qa_report'
  | 'security_audit'
  | 'runbook'
  | 'decision_record';

export interface ArtifactComment {
  id: string;
  planRevision?: string;
  targetKey?: string;
  targetLabel?: string;
  authorId?: string;
  author?: string;
  authorName?: string;
  authorRole?: Role | 'brain' | 'vertical';
  body?: string;
  content?: string;
  delivery?: {
    sessionId: string;
    paneId: string;
    acknowledgedAt: string;
  };
  createdAt: string;
}

export interface CollaborationArtifact {
  id: string;
  sessionId?: string;
  planId?: string;
  stepId?: string;
  agentId?: string;
  kind: CollaborationArtifactKind;
  title: string;
  summary: string;
  contentMarkdown?: string;
  filePaths?: string[];
  verticalId: string;
  authorId?: string;
  author?: string;
  authorName?: string;
  createdBy?: string;
  status?: 'draft' | 'in_review' | 'approved' | 'rejected' | 'superseded';
  comments?: ArtifactComment[];
  createdAt: string;
  updatedAt?: string;
}

export interface DecisionChallenge {
  id: string;
  sessionId?: string;
  targetArtifactId?: string;
  raisedByVerticalId?: string;
  raisedByName?: string;
  challengerName?: string;
  severity: 'low' | 'medium' | 'high' | 'critical';
  category: 'architecture' | 'security' | 'quality' | 'policy' | 'performance';
  objection?: string;
  requiredAction?: string;
  question?: string;
  rationale?: string;
  status: 'open' | 'resolved' | 'verified' | 'accepted' | 'dismissed';
  resolution?: string;
  resolutionNote?: string;
  createdAt: string;
  resolvedAt?: string;
}

export interface BrainSession {
  id: string;
  title: string;
  projectId?: string;
  repositoryId?: string;
  status: 'active' | 'archived' | 'completed';
  mode?: OrchestrationMode;
  stage?: BrainWorkflowStage;
  activeVerticalIds?: string[];
  activePlanId?: string;
  messages: BrainMessage[];
  events?: BrainEvent[];
  artifacts?: CollaborationArtifact[];
  challenges?: DecisionChallenge[];
  wakeups?: Array<{
    id: string;
    at: string;
    note: string;
    createdAt: string;
    firedAt?: string;
  }>;
  createdByUserId?: string;
  createdByName?: string;
  createdBy?: string;
  createdAt: string;
  updatedAt: string;
}

export type StepLevel = 'facile' | 'medio' | 'difficile' | 'analysis' | 'implementation' | 'verification' | 'approval' | 'delivery';

export interface StepRoute {
  agent: string;
  model: string;
  routeKey?: string;
  note?: string;
  routeId?: string;
  provider?: string;
  modelId?: string;
  reason?: string;
}

export interface OrchestrationStep {
  id: string;
  order: number;
  title: string;
  description?: string;
  verticalId: string;
  verticalCode?: string;
  verticalName?: string;
  kind?: string;
  level?: StepLevel;
  lane?: number;
  dependsOnStepIds: string[];
  assignedAgentId?: string;
  assignedAgentName?: string;
  assignedCliId?: string;
  priority?: TaskPriority;
  riskLevel?: RiskLevel;
  executionMode?: OrchestrationMode;
  status:
    | 'pending'
    | 'ready'
    | 'assigned'
    | 'running'
    | 'awaiting_approval'
    | 'review_required'
    | 'blocked'
    | 'succeeded'
    | 'completed'
    | 'failed'
    | 'cancelled'
    | 'skipped';
  requiresApproval?: boolean;
  approvalId?: string;
  workspaceId?: string;
  taskId?: string;
  runId?: string;
  contextPackage?: ContextPackage;
  route?: StepRoute;
  retryCount: number;
  maxRetries?: number;
  nextRetryAt?: string;
  waitingForMachine?: string | boolean;
  waitingSince?: string;
  stallWarnedForActivityAt?: string;
  estimatedCostUsd?: number;
  actualCostUsd?: number;
  outputSummary?: string;
  error?: string;
  evidence: EvidenceReference[];
  startedAt?: string;
  completedAt?: string;
}

export interface OrchestrationPlan {
  id: string;
  sessionId: string;
  projectId?: string;
  repositoryId?: string;
  title: string;
  objective: string;
  summary?: string;
  mode: OrchestrationMode;
  stage: BrainWorkflowStage;
  riskLevel: RiskLevel;
  deliveryState?: string;
  paused?: boolean;
  involvedVerticalIds: string[];
  securityPolicyGate: {
    required: boolean;
    blocked: boolean;
    reason?: string;
    approvalId?: string;
  };
  requiresHumanApproval?: boolean;
  securityBlocked?: boolean;
  approvalId?: string;
  reviewReportId?: string;
  prUrl?: string;
  status?: 'draft' | 'awaiting_approval' | 'approved' | 'running' | 'completed' | 'failed' | 'cancelled';
  steps: OrchestrationStep[];
  artifacts?: CollaborationArtifact[];
  evidence: EvidenceReference[];
  reviewComments?: ArtifactComment[];
  modelRouteUsed?: {
    routeId: string;
    name: string;
    provider: ModelRouteProvider;
    modelId: string;
  };
  estimatedCostUsd?: number;
  actualCostUsd?: number;
  estimatedTotalCostUsd?: number;
  actualTotalCostUsd?: number;
  createdBy?: string;
  createdAt: string;
  updatedAt: string;
  completedAt?: string;
}

export type MemoryType =
  | 'organization'
  | 'project'
  | 'repository'
  | 'technical_debt'
  | 'agent'
  | 'run_history'
  | 'operational_knowledge'
  | 'user_preference'
  | 'best_practice'
  | 'lesson_learned'
  | 'architecture'
  | 'architecture_decision'
  | 'engineering_decision'
  | 'security_guardrail'
  | 'coding_convention'
  | 'incident_postmortem'
  | 'runbook_note'
  | 'project_fact';

export type MemoryScope = 'organization' | 'project' | 'repository' | 'vertical';
export type MemoryStatus = 'active' | 'approved_decision' | 'superseded' | 'invalidated';

export interface MemoryEntry {
  id: string;
  type: MemoryType;
  title: string;
  content: string;
  scope: MemoryScope;
  projectId?: string;
  repositoryId?: string;
  verticalId?: string;
  source: string;
  author: string;
  confidence: number;
  version: number;
  status: MemoryStatus;
  supersedesId?: string;
  supersededById?: string;
  invalidationReason?: string;
  evidenceRefs: string[];
  createdAt: string;
  updatedAt: string;
}

export type ModelRole =
  | 'chief_intelligence'
  | 'fast_reasoning'
  | 'coding'
  | 'security'
  | 'vision'
  | 'evaluator';

export type ModelRouteProvider =
  | 'openhands'
  | 'eros'
  | 'mcp'
  | 'openai_compatible'
  | 'anthropic_compatible'
  | 'gemini_compatible'
  | 'gemini'
  | 'anthropic'
  | 'local';

export interface ModelRoute {
  id: string;
  name: string;
  provider: ModelRouteProvider;
  modelId: string;
  role?: ModelRole;
  endpointUrl?: string;
  fallbackRouteId?: string;
  toolCallParser?: string;
  safetyProfile?: {
    requiresSandbox: boolean;
    confirmDestructiveOps: boolean;
    maxReasoningLoops: number;
    noDirectAdminAuthority: boolean;
    vramRequirementGb?: number;
    candidateStatus: 'approved' | 'candidate' | 'evaluating' | 'rejected' | 'deprecated';
    deploymentHint?: string;
  };
  verticalIds: string[];
  taskTypes: string[];
  complexity: 'low' | 'medium' | 'high' | 'any';
  costTier: 'low' | 'medium' | 'high';
  latencyTier: 'fast' | 'balanced' | 'deep';
  contextWindowTokens: number;
  supportsTools: boolean;
  enabled: boolean;
  priority: number;
  configured: boolean;
  totalRequests: number;
  totalTokens: number;
  totalCostUsd: number;
  lastError?: string;
  updatedAt: string;
}

export interface ModelRouteResolution {
  selected: ModelRoute | null;
  fallbackChain: ModelRoute[];
  reason: string;
  route?: ModelRoute | null;
  fallbackUsed?: boolean;
}

export interface ContextPackage {
  stepId: string;
  verticalId: string;
  projectSummary?: string;
  repositoryContext?: string;
  taskSpec?: string;
  relevantArchitectureNodes: string[];
  dependencies?: string[];
  approvedDecisions?: string[];
  securityPolicy?: string[];
  generatedAt?: string;
  expectedOutput?: string;
  indexedCommitSha?: string;
  projectName?: string;
  repositoryFullName?: string;
  objective?: string;
  relevantFiles: string[];
  relevantSymbols?: string[];
  memories?: Array<{ id: string; title: string; content: string }>;
  policies?: string[];
  constraints: string[];
}

export interface ProjectContextBundle {
  project: {
    id: string;
    key: string;
    name: string;
    description: string;
    environment: string;
    status: string;
  } | null;
  repositories: Array<{
    id: string;
    fullName: string;
    defaultBranch: string;
    language: string | null;
    syncStatus: Repository['syncStatus'];
    indexStatus?: IndexStatus;
    indexedCommitSha?: string;
  }>;
  techStack: string[];
  intelligenceSummary?: {
    indexedRepositories: number;
    totalFilesIndexed: number;
    totalApiEndpoints: number;
    totalDatabaseSchemas: number;
    totalTestSuites: number;
    architectureNodes: string[];
    provenance: Array<{
      repositoryFullName: string;
      branch: string;
      commitSha: string;
      indexedAt: string;
      status: IndexStatus;
    }>;
  };
  activeTasks: Array<{
    id: string;
    key: string;
    title: string;
    status: TaskStatus;
    priority: TaskPriority;
    verticalId?: string;
  }>;
  openPullRequests: Array<{
    repoFullName: string;
    number: number;
    title: string;
    author: string;
    url: string;
  }>;
  recentRuns: Array<{
    id: string;
    provider: AgentProvider;
    status: RunStatus;
    summary: string;
    costUsd?: number;
  }>;
  activeIncidents: Array<{
    id: string;
    title: string;
    severity: IncidentSeverity;
    status: IncidentStatus;
  }>;
  adrs: Array<{
    id: string;
    title: string;
    updatedAt: string;
  }>;
  technicalDebt: Array<{
    id: string;
    title: string;
    content: string;
  }>;
  securityConstraints: string[];
  recentDecisions: Array<{
    id: string;
    title: string;
    version: number;
    status: MemoryStatus;
    updatedAt: string;
  }>;
  scopedMemoryCount: number;
}

// ============================================================================
// Repository Intelligence & Indexing
// ============================================================================

export type IndexStatus = 'idle' | 'not_indexed' | 'queued' | 'indexing' | 'indexed' | 'partial' | 'stale' | 'ready' | 'failed' | 'error';

export interface DetectedTechnology {
  name: string;
  category: 'language' | 'framework' | 'database' | 'runtime' | 'tooling' | 'infra' | 'build' | 'testing' | 'protocol' | 'ci';
  confidence: number;
  evidenceFile?: string;
  evidenceDetail?: string;
}

export interface IndexedSymbol {
  name: string;
  kind: 'function' | 'class' | 'interface' | 'type' | 'const' | 'route' | 'table' | 'component' | 'struct' | 'trait';
  filePath?: string;
  line: number;
  exported: boolean;
  signature?: string;
}

export interface IndexedFileEntry {
  path: string;
  kind?: 'source' | 'test' | 'config' | 'infra' | 'doc' | 'schema';
  language: string;
  sizeBytes: number;
  lineCount?: number;
  sha256: string;
  lastModifiedAt?: string;
  imports: string[];
  exports?: string[];
  symbols: IndexedSymbol[];
  isTest?: boolean;
}

export interface ArchitectureNode {
  id: string;
  name: string;
  label?: string;
  kind: 'application' | 'service' | 'module' | 'library' | 'database' | 'external_integration' | 'package' | 'api';
  description?: string;
  mainFiles: string[];
  apis: string[];
  tests: string[];
  competentVerticalIds: string[];
  lastModifiedAt?: string;
  filePath?: string;
}

export interface ArchitectureEdge {
  id: string;
  fromNodeId: string;
  toNodeId: string;
  relation: 'imports' | 'calls' | 'reads' | 'writes' | 'renders' | 'persists_to' | 'integrates_with';
  evidenceFile?: string;
  evidenceDetail?: string;
  from?: string;
  to?: string;
}

export interface ApiEndpointEntry {
  method: string;
  path: string;
  framework?: string;
  filePath: string;
  line: number;
  authRequired?: boolean;
  authProtected?: boolean;
}

export interface DatabaseSchemaEntry {
  name: string;
  engine: string;
  kind?: 'table' | 'collection' | 'model' | 'store_entity';
  filePath: string;
  fields: string[];
  columns?: string[];
}

export interface TestMappingEntry {
  testFile: string;
  framework?: string;
  targetFiles?: string[];
  coveredFiles: string[];
  testCount?: number;
}

export interface TechnicalDebtFinding {
  id: string;
  severity: 'low' | 'medium' | 'high';
  category?: string;
  filePath: string;
  line?: number;
  summary: string;
  message?: string;
}

export interface ProjectIntelligenceIndex {
  id: string;
  projectId: string;
  repositoryId: string;
  repositoryFullName: string;
  sourceType: 'local_git' | 'github_api';
  version: number;
  branch: string;
  commitSha: string;
  workingTreeDirty?: boolean;
  status: IndexStatus;
  indexedAt: string;
  durationMs?: number;
  filesIndexed: number;
  filesSkippedIncremental?: number;
  totalLines?: number;
  excludePatterns: string[];
  partialErrors: string[];
  directories: Array<{
    path: string;
    kind: string;
    fileCount: number;
    languages?: string[];
  }>;
  languages?: Record<string, number>;
  technologies: DetectedTechnology[];
  files: IndexedFileEntry[];
  architecture: {
    nodes: ArchitectureNode[];
    edges: ArchitectureEdge[];
  };
  apiCatalog: ApiEndpointEntry[];
  databaseCatalog: DatabaseSchemaEntry[];
  testCatalog: TestMappingEntry[];
  configFiles: string[];
  technicalDebtFindings: TechnicalDebtFinding[];
  securityFindings: TechnicalDebtFinding[];
  summary?: string;
  error?: string;
}

export interface IntelligenceQueryResult {
  answer: string;
  matchedFiles: string[];
  matchedApis: ApiEndpointEntry[];
  matchedNodes: ArchitectureNode[];
  provenance: Array<{
    repositoryId?: string;
    repositoryFullName: string;
    branch?: string;
    commitSha: string;
    indexedAt: string;
    status?: IndexStatus;
  }>;
}

// ============================================================================
// Execution Workspaces, Scheduler & Automated Review
// ============================================================================

export interface SchedulerConfig {
  maxConcurrentAgents: number;
  defaultTimeoutMs: number;
  maxRetries: number;
  backoffBaseMs: number;
}

export interface ExecutionWorkspace {
  id: string;
  planId: string;
  stepId: string;
  projectId?: string;
  repositoryId?: string;
  repositoryFullName?: string;
  mode?: 'git_worktree' | 'openhands_sandbox' | 'local_directory' | 'no_local_repo_attached';
  branchName: string;
  worktreePath?: string;
  baseCommitSha?: string;
  status: 'creating' | 'created' | 'active' | 'diff_ready' | 'clean' | 'cleaned' | 'dirty' | 'conflict' | 'merged' | 'closed' | 'error' | 'failed';
  changedFiles: string[];
  diffPreview?: string;
  error?: string;
  createdAt: string;
  updatedAt: string;
}

export interface ReviewFinding {
  id: string;
  severity: 'info' | 'warning' | 'error' | 'low' | 'medium' | 'high' | 'critical';
  category: 'security' | 'conflict' | 'testing' | 'style' | 'architecture';
  filePath?: string;
  line?: number;
  summary: string;
}

export interface ReviewReport {
  id: string;
  planId: string;
  projectId?: string;
  status:
    | 'passed'
    | 'warnings'
    | 'failed'
    | 'verified_ready_for_human'
    | 'changes_requested'
    | 'pending_review'
    | 'human_approved'
    | 'rejected';
  passed?: boolean;
  selfApprovalBlocked: boolean;
  reviewerVerticalIds?: string[];
  checkedFiles: string[];
  conflicts: string[];
  findings: ReviewFinding[];
  summary?: string;
  approvedGitHubHead?: {
    repositoryId: string;
    branch: string;
    sha: string;
  };
  decidedBy?: string;
  decidedAt?: string;
  decisionNote?: string;
  createdAt: string;
}

// ============================================================================
// Governor, Policy Engine, Skills, Benchmarks & Continuous Engineering
// ============================================================================

export type BrainResponsibility =
  | 'COMMAND'
  | 'REASON'
  | 'DELEGATE'
  | 'GOVERN'
  | 'IMPROVE'
  | 'intake_routing'
  | 'plan_authoring'
  | 'code_execution'
  | 'code_review'
  | 'security_audit'
  | 'deployment_release'
  | 'incident_response'
  | 'knowledge_curation'
  | 'autonomous_maintenance';

export type PolicyVerdict = 'allow' | 'require_approval' | 'deny';

export interface PolicyEvaluationResult {
  verdict: PolicyVerdict;
  requiresHumanApproval: boolean;
  matchedRules: string[];
  reasons: string[];
  selfApprovalBlocked?: boolean;
  opaInput?: Record<string, unknown>;
  evaluatedAt: string;
}

export interface GovernanceDecision {
  id: string;
  title: string;
  objective: string;
  responsibility: BrainResponsibility;
  priority: TaskPriority;
  scope: string;
  projectId?: string;
  owner: string;
  deadline?: string;
  budgetLimitUsd: number;
  dependencies: string[];
  riskLevel: RiskLevel;
  destructive: boolean;
  requestedTools: string[];
  requiredApprovals: string[];
  requiredEvidence: string[];
  proposedBy: 'human' | 'brain' | 'model' | 'agent' | 'continuous_engineering';
  proposedByModelId?: string;
  policyEvaluation: PolicyEvaluationResult;
  status: 'proposed' | 'awaiting_approval' | 'authorized' | 'challenged' | 'revised' | 'verified' | 'rejected';
  planId?: string;
  approvalId?: string;
  challenges: DecisionChallenge[];
  decidedBy?: string;
  decidedAt?: string;
  decisionNote?: string;
  createdAt: string;
  updatedAt: string;
}

export interface SkillInjectionScan {
  safe: boolean;
  riskScore: number;
  findings: string[];
  scannedAt: string;
}

export interface AgentSkill {
  id: string;
  slug: string;
  name: string;
  version: string;
  owner: string;
  category: string;
  description: string;
  compatibility: string[];
  sources?: string[];
  allowedTools: string[];
  verificationCriteria: string[];
  grantsPermissions?: boolean;
  markdownBody: string;
  sourceType: 'builtin' | 'builtin_catalog' | 'local_skill_md' | 'remote_mcp_extension' | 'github' | 'custom';
  trustStatus: 'approved' | 'pending_review' | 'under_review' | 'quarantined' | 'deprecated';
  injectionScan: SkillInjectionScan;
  pendingProposal?: {
    id: string;
    proposedVersion: string;
    rationale: string;
    proposedBy: string;
    markdownDelta: string;
    status: 'pending_review' | 'approved' | 'rejected';
    decidedBy?: string;
    decidedAt?: string;
    createdAt: string;
  };
  createdAt?: string;
  updatedAt: string;
}

export interface CapabilityRegistryEntry {
  id: string;
  providerName: string;
  protocol:
    | 'mcp_http'
    | 'mcp_stdio'
    | 'mcp_streamable_http'
    | 'rest'
    | 'rest_api'
    | 'cli'
    | 'builtin'
    | 'agent_server'
    | 'sql_readonly'
    | 'infra_adapter';
  endpointUrl?: string;
  status: 'connected' | 'unconfigured' | 'unverified' | 'quarantined' | 'error';
  priority?: string | number;
  version?: string;
  description?: string;
  allowedProjects: string[];
  linkedSkillSlugs?: string[];
  lastVerifiedAt?: string;
  updatedAt?: string;
  tools: Array<{
    name: string;
    description?: string;
    capability?: string;
    riskLevel: RiskLevel;
    readOnly?: boolean;
    allowedByPolicy: boolean;
    descriptionSafe: boolean;
    sideEffects: string;
    scope?: string;
    requiresApproval: boolean;
  }>;
  lastProbedAt?: string;
}

export interface TelemetrySpan {
  id?: string;
  spanId: string;
  traceId: string;
  parentSpanId?: string;
  name: string;
  component: string;
  status: 'ok' | 'error' | 'blocked';
  startedAt: string;
  endedAt: string;
  durationMs: number;
  exportedToOtlp?: boolean;
  attributes: Record<string, string | number | boolean>;
}

export interface SbomComponent {
  name: string;
  version: string;
  ecosystem: 'npm' | 'pypi' | 'cargo' | 'go' | 'other';
  purl: string;
  scope: 'required' | 'optional';
  sourceFile: string;
}

export interface CycloneDxSbomSummary {
  bomFormat: 'CycloneDX';
  format?: 'CycloneDX';
  specVersion: string;
  serialNumber?: string;
  generatedAt: string;
  repositoryFullName?: string;
  componentCount: number;
  totalComponents?: number;
  ecosystems: Record<string, number>;
  components: SbomComponent[];
}

export interface ContinuousFinding {
  id: string;
  severity: 'low' | 'medium' | 'high' | 'critical';
  category: 'vulnerability' | 'dependency' | 'security' | 'architecture' | 'testing' | 'debt' | 'drift' | 'tech_debt' | 'test_gap';
  title: string;
  detail: string;
  description?: string;
  evidenceFile?: string;
  filePath?: string;
  recommendedVerticalId: string;
  tool?: string;
}

export interface ContinuousEngineeringReport {
  id: string;
  projectId?: string;
  repositoryId?: string;
  repositoryFullName?: string;
  generatedAt: string;
  durationMs?: number;
  status?: 'healthy' | 'attention_required' | 'critical';
  findings: ContinuousFinding[];
  proposedDecisionCount?: number;
  sbom: CycloneDxSbomSummary;
  toolAvailability: {
    osvScanner: boolean;
    trivy: boolean;
    renovateConfig?: boolean;
    cyclonedxFormat?: boolean;
  };
}

export interface BenchmarkTaskResult {
  taskId: string;
  category: string;
  title: string;
  mode?: string;
  passed: boolean;
  score: number;
  latencyMs: number;
  tokensUsed: number;
  estimatedCostUsd: number;
  policyCompliant: boolean;
  evidence?: string;
  notes?: string;
}

export interface ModelBenchmarkRun {
  id: string;
  routeId: string;
  modelName: string;
  modelId: string;
  provider?: ModelRouteProvider;
  targetRole: ModelRole;
  executionMode: string;
  endpointStatus: string;
  passedTasks: number;
  totalTasks: number;
  overallScore: number;
  policyComplianceRate: number;
  avgLatencyMs: number;
  totalTokens: number;
  totalCostUsd: number;
  recommendation:
    | 'approved_candidate'
    | 'needs_sandbox_supervision'
    | 'rejected'
    | 'endpoint_required_for_model_promotion';
  results: BenchmarkTaskResult[];
  createdBy: string;
  createdAt: string;
  error?: string;
}

// ============================================================================
// Phase 11 — Autonomous Governor, Model Comparison & Herdr Multi-CLI Fabric
// ============================================================================

export interface LiveCapabilityCheck {
  id: string;
  name: string;
  category: 'inference' | 'observability' | 'security_scanner' | 'control_plane' | 'source_control' | 'execution' | 'mcp' | 'llm' | 'vcs' | 'runtime' | 'scanner' | 'telemetry';
  endpointOrBinary?: string;
  credentialSource?: string;
  configured?: boolean;
  reachable?: boolean;
  status: 'connected' | 'degraded' | 'unreachable' | 'unconfigured' | 'local_only' | 'not_installed' | 'ready' | 'error';
  latencyMs?: number;
  versionOrModels?: string[];
  remediationHint?: string;
  detail: string;
  checkedAt: string;
}

export interface CapabilityActivationSnapshot {
  id: string;
  checkedAt: string;
  durationMs: number;
  connectedCount: number;
  totalCount: number;
  readyForLiveAutonomy: boolean;
  blockingGaps: string[];
  checks: LiveCapabilityCheck[];
}

export interface ModelDimensionScores {
  planning: number;
  coding: number;
  security: number;
  toolCalling: number;
  evaluation: number;
}

export interface ModelComparisonCandidate {
  routeId: string;
  modelName?: string;
  modelId: string;
  provider?: ModelRouteProvider;
  endpointConfigured?: boolean;
  liveVerified: boolean;
  executionMode?: string;
  dimensions: ModelDimensionScores;
  weightedScore: number;
  policyComplianceRate: number;
  avgLatencyMs: number;
  estimatedCostUsd: number;
  eligibleForPromotion: boolean;
  disqualificationReason?: string;
  benchmarkRunId?: string;
}

export interface ModelComparisonReport {
  id: string;
  targetRole: ModelRole;
  createdAt: string;
  createdBy: string;
  candidates: ModelComparisonCandidate[];
  selectionDecision:
    | 'promoted_active'
    | 'tie_requires_human'
    | 'blocked_policy_failure'
    | 'blocked_no_live_benchmark';
  selectedRouteId?: string;
  selectedModelId?: string;
  rationale: string;
  autoSelectionApplied: boolean;
}

export type MandateAutonomyMode =
  | 'observe_and_propose'
  | 'supervised_closed_loop'
  | 'observe_only'
  | 'propose_and_wait'
  | 'bounded_auto';

export type MandateCheckScope =
  | 'security'
  | 'dependencies'
  | 'sbom'
  | 'ci_pipeline'
  | 'architecture_drift'
  | 'quality'
  | 'ci_health'
  | 'security_scan'
  | 'dependency_audit'
  | 'test_coverage'
  | 'tech_debt';

export interface AutonomousMandate {
  id: string;
  title: string;
  name?: string;
  projectId: string;
  repositoryId: string;
  repositoryFullName: string;
  mandatePrompt?: string;
  autonomyMode: MandateAutonomyMode;
  checks: MandateCheckScope[];
  protectedOperations?: string[];
  intervalSeconds: number;
  maxCycleBudgetUsd: number;
  spentBudgetUsd: number;
  dailyBudgetCapUsd?: number;
  spentTodayUsd?: number;
  status: 'active' | 'paused' | 'halted_budget' | 'error';
  cyclesCompleted: number;
  signalsDetectedTotal: number;
  workflowsCompletedTotal: number;
  lastCycleAt?: string;
  nextCycleAt?: string;
  lastCycleSummary?: string;
  lastError?: string;
  createdBy: string;
  createdAt: string;
  updatedAt: string;
}

export interface PortfolioSignal {
  id: string;
  mandateId?: string;
  projectId?: string;
  repositoryId?: string;
  repositoryFullName: string;
  fingerprint: string;
  source:
    | MandateCheckScope
    | 'github_ci'
    | 'github_issue'
    | 'sbom_dependency'
    | 'osv_scanner'
    | 'trivy'
    | 'architecture_drift'
    | 'quality_gate'
    | 'github_webhook'
    | 'eros_event'
    | 'scanner';
  severity: 'low' | 'medium' | 'high' | 'critical';
  title: string;
  detail: string;
  description?: string;
  evidenceFile?: string;
  recommendedVerticalId: string;
  requiresProtectedOperation: boolean;
  workflowId?: string;
  status: 'open' | 'workflow_active' | 'in_progress' | 'resolved' | 'ignored' | 'dismissed';
  detectedAt: string;
  resolvedAt?: string;
}

export type ClosedLoopStage =
  | 'detected'
  | 'decision_created'
  | 'plan_generated'
  | 'awaiting_authorization'
  | 'executing'
  | 'in_review'
  | 'verified'
  | 'pr_ready'
  | 'memory_updated'
  | 'completed'
  | 'failed'
  | 'blocked'
  | 'halted_budget';

export interface ClosedLoopWorkflow {
  id: string;
  idempotencyKey: string;
  mandateId: string;
  signalId: string;
  projectId?: string;
  repositoryId: string;
  repositoryFullName: string;
  title: string;
  severity: 'low' | 'medium' | 'high' | 'critical';
  currentStage: ClosedLoopStage;
  stageHistory: Array<{
    stage: ClosedLoopStage;
    status: 'ok' | 'waiting' | 'blocked' | 'error';
    summary: string;
    actor: string;
    timestamp: string;
    evidenceRef?: string;
  }>;
  planId?: string;
  decisionId?: string;
  approvalId?: string;
  reviewReportId?: string;
  memoryEntryId?: string;
  prUrl?: string;
  pullRequestUrl?: string;
  pullRequestStatus:
    | 'none'
    | 'not_applicable'
    | 'draft'
    | 'open'
    | 'pr_created'
    | 'ready_for_pr'
    | 'token_required'
    | 'merged'
    | 'closed'
    | 'blocked_protected';
  requiresHumanAuthorization: boolean;
  estimatedCostUsd: number;
  retryCount: number;
  maxRetries: number;
  workerOwnerPid?: number;
  authorizedBy?: string;
  authorizedAt?: string;
  recoveryAttempts: number;
  nextRetryAt?: string;
  lastError?: string;
  createdAt: string;
  updatedAt: string;
  completedAt?: string;
}

export interface DaemonRuntimeState {
  enabled?: boolean;
  running?: boolean;
  mode: 'embedded_bff' | 'headless_daemon';
  workerPid?: number;
  startedAt?: string;
  tickIntervalSeconds?: number;
  tickIntervalMs?: number;
  ticksCompleted: number;
  totalTicks?: number;
  failedCyclesTotal: number;
  consecutiveErrors: number;
  processedIdempotencyKeys: string[];
  recoveredWorkflowsTotal: number;
  lastRecoveryAt?: string;
  lastRecoverySummary?: string;
  lastTickAt?: string;
  lastTickSummary?: string;
  activeMandateCount?: number;
  lastError?: string;
}

export interface PortfolioReadinessReport {
  status: 'not_yet_proven' | 'pilot_single_repo' | 'multi_repo_verified';
  managedRepositoriesCount: number;
  activeMandatesCount: number;
  verifiedRepositoriesCount: number;
  completedClosedLoopsCount: number;
  liveCapabilitiesConnected: number;
  liveCapabilitiesTotal: number;
  liveInferenceReady: boolean;
  liveScannersReady: boolean;
  criteria: Array<{
    id: string;
    label: string;
    met: boolean;
    detail: string;
  }>;
  summary: string;
}

// ============================================================================
// Herdr Multi-CLI Execution Fabric
// ============================================================================

export type HerdrControlKey = 'enter' | 'esc' | 'ctrl+c' | 'y' | 'n' | 'tab' | 'up' | 'down' | 'space';

export type HerdrSessionState =
  | 'starting'
  | 'running'
  | 'idle'
  | 'awaiting_input'
  | 'completed'
  | 'failed'
  | 'stopped'
  | 'disconnected'
  | 'runtime_unavailable';

export interface HerdrCliProfile {
  id: string;
  name: string;
  binary: string;
  supportTier: 'full_session_resume' | 'terminal_state_only' | 'managed_pty' | 'experimental';
  supportsSessionResume: boolean;
  recommendedVerticalIds: string[];
  defaultCapabilities: string[];
  notes: string;
  binaryInstalledLocally?: boolean;
  localVersion?: string;
  /** The models this CLI takes on the command line, first is its default. Empty when it has its own picker. */
  models?: string[];
  /** True when the CLI holds a long list of its own and validates whatever model id it is given. */
  modelsOpen?: boolean;
  /** How this CLI is told a model: the flag it expects, and how the pair is written. */
  modelFlag?: { flag: string; style: 'equals' | 'space' | 'config' };
  /** Reasoning efforts this CLI accepts. Absent or empty keeps its own default. */
  efforts?: string[];
}

export interface HerdrRuntimeStatus {
  provider?: string;
  installed: boolean;
  daemonRunning?: boolean;
  socketReachable: boolean;
  socketPath?: string;
  version?: string;
  transportMode?: 'socket_api' | 'cli_binary' | 'not_installed';
  activePanesDiscovered?: number;
  activePaneCount?: number;
  installedCliCount?: number;
  totalCatalogClis?: number;
  machinesCount?: number;
  detail: string;
  persistenceSemantics?: string;
  remediationHint?: string;
  error?: string;
  checkedAt: string;
}

export interface HerdrTerminalLine {
  timestamp: string;
  stream: 'stdout' | 'stderr' | 'system' | 'prompt';
  text: string;
}

export interface HerdrStructuredEvidence {
  extractedAt?: string;
  summary: string;
  detectedFiles: string[];
  detectedCommands: string[];
  testsMentioned?: boolean;
  errorsDetected: string[];
  git?: {
    currentCommitSha: string;
    trackedDiff: string;
    status: string;
    untrackedFiles?: string[];
    branchName?: string;
    diffCheckExitCode?: string | number | null;
  };
  attachedToPlanId?: string;
  attachedEvidenceId?: string;
  filesModified?: string[];
  testsRun?: string[];
  commandsExecuted?: string[];
  warnings?: string[];
}

export interface HerdrUsageTelemetry {
  inputTokens: number;
  outputTokens: number;
  totalTokens: number;
  estimatedCostUsd: number;
  costUsd?: number;
  model?: string;
  durationMs?: number;
  lastParsedAt?: string;
}

export interface HerdrDiffFileSummary {
  path: string;
  status: string;
  additions: number;
  deletions: number;
}

export interface HerdrDiffSummary {
  sessionId?: string;
  branchName?: string;
  baseCommitSha?: string;
  currentCommitSha?: string;
  clean: boolean;
  files: HerdrDiffFileSummary[];
  diffText: string;
  patch?: string;
  totalAdditions?: number;
  totalDeletions?: number;
}

export interface HerdrSession {
  id: string;
  paneId: string;
  nativePaneId?: string;
  cliId: string;
  cliName: string;
  supportTier?: HerdrCliProfile['supportTier'];
  cliBinary?: string;
  title: string;
  projectId?: string;
  repositoryId?: string;
  repositoryFullName?: string;
  verticalId?: string;
  agentId?: string;
  brainSessionId?: string;
  streamSessionId?: string;
  planId?: string;
  stepId?: string;
  workflowId?: string;
  machineId?: string;
  machineLabel?: string;
  workingDirectory: string;
  worktreePath?: string;
  baseCommitSha?: string;
  baseBranch?: string;
  branchName?: string;
  briefPath?: string;
  worktreeClosedAt?: string;
  state: HerdrSessionState;
  executionMode: 'live_herdr_cli' | 'herdr_not_installed' | 'simulated_fallback';
  resumeSessionId?: string;
  lastPrompt?: string;
  lastActivityAt?: string;
  lastHeartbeatAt?: string;
  agentState?: 'working' | 'idle' | 'blocked' | 'done' | 'offline';
  agentRegistrationId?: string;
  model?: string;
  stoppedAt?: string;
  terminalBuffer: HerdrTerminalLine[];
  terminalLines?: HerdrTerminalLine[];
  activeSkillSlugs?: string[];
  activeMcpServerIds?: string[];
  activePluginIds?: string[];
  missionMcpTools?: string[];
  splitPaneIds?: string[];
  budgetLimitUsd?: number;
  idleTimeoutMinutes?: number;
  costUsd?: number;
  structuredEvidence?: HerdrStructuredEvidence;
  usage?: HerdrUsageTelemetry;
  prNumber?: number;
  prUrl?: string;
  prMerged?: boolean;
  expectedLaunch?: {
    binary?: string;
    model: string;
    agentName?: string;
  };
  modelVerifiedAt?: string;
  modelMismatch?: string;
  remoteProofLabel?: string;
  createdBy: string;
  createdAt: string;
  updatedAt: string;
}

export interface HerdrMachine {
  id: string;
  label: string;
  sshHost: string;
  sshUser?: string;
  host?: string;
  port?: number;
  status: 'connected' | 'unverified' | 'unreachable' | 'online' | 'offline' | 'unknown';
  notes?: string;
  installedClis?: string[];
  lastCheckedAt?: string;
  lastError?: string;
  createdAt: string;
  updatedAt: string;
}

export interface HerdrReconcileResult {
  checkedAt: string;
  discoveredPanes: number;
  reattachedCount: number;
  adoptedCount: number;
  stoppedOrphanCount: number;
  adoptedSessionIds: string[];
  stoppedSessionIds: string[];
  detail: string;
}

export interface HerdrRoutingRecommendation {
  stepId: string;
  stepTitle?: string;
  verticalId: string;
  recommendedCliId: string;
  recommendedCliName?: string;
  supportTier?: HerdrCliProfile['supportTier'];
  fallbackCliIds?: string[];
  rationale?: string;
  reason?: string;
}

/**
 * The project brain as the Rust control plane returns it
 * (`GET /api/v1/projects/{project_id}/brain/search`, `crates/control-plane/src/brain/models.rs`).
 * snake_case on purpose: the desktop renders what Rust serialized, it does not rename the fields.
 */

/** What the chat composer may offer, from `GET /api/v1/orchestrator/options`. */
export interface ChatOptions {
  models: Array<{ id: string; label: string; source: 'claude' | 'endpoint'; available: boolean }>;
  /** What the configured model server is called, when it is one of ours (`OpenVidia`). */
  endpoint_name?: string | null;
  default_model: string | null;
  efforts: string[];
  /** Every coding CLI from the Herdr catalog, installed or not. */
  clis: Array<{ id: string; label: string; available: boolean; models: string[]; models_open: boolean; efforts: string[] }>;
  agents: Array<{ id: string; name: string }>;
  /** The used fraction of each window of the Claude subscription, once a Claude turn has run. */
  usage: Array<{ window: string; used: number; resets_at: number }>;
}

/** Read-only view of cloud infrastructure (GET /api/v1/cloud/ovh/*). */

/** Null when the machine would not say. */
export interface CloudOvhServices {
  docker: boolean | null;
  ssh: boolean | null;
  ufw: boolean | null;
  fail2ban: boolean | null;
}

export interface CloudOvhStatus {
  /** `ok`, `attention`, `unwell` or `unknown`. */
  status: string;
  reasons: string[];
  read_at: string;
  os: string;
  hostname: string;
  kernel: string;
  uptime: string;
  ip: string;
  ram: string;
  disk: string;
  cpu: string;
  arch: boolean;
  services: CloudOvhServices;
  username: string;
}

export interface CloudOvhConfig {
  hostname: string | null;
  timezone: string | null;
  locale: string | null;
  username: string | null;
  ssh_key_path: string | null;
  git_username: string | null;
  git_email: string | null;
  default_branch: string | null;
  git_editor: string | null;
  mirror_country: string | null;
}

export interface CloudResource {
  id: string;
  organization_id: string;
  project_id: string | null;
  provider: string;
  resource_type: string;
  name: string;
  status: string;
  region: string | null;
  created_at: string;
  updated_at: string;
}

export interface CloudCredentialSummary {
  id: string;
  organization_id: string;
  project_id: string | null;
  provider: string;
  name: string;
  last_checked_at: string | null;
  created_at: string;
  updated_at: string;
}

export interface GcpProject {
  project_id: string;
  source: string;
}

export interface GcpProjectsResponse {
  configured: boolean;
  projects: GcpProject[];
}

export interface CloudGcpInstance {
  project: string;
  name: string;
  zone: string;
  status: string;
  machine_type: string;
  internal_ip: string | null;
  external_ip: string | null;
  creation_timestamp: string | null;
  gpu: string | null;
  /** When Google stops it by itself. */
  stops_at: string | null;
}

/** A Google Cloud machine as a person asks for it. */
export interface CloudMachineSpec {
  project: string;
  name: string;
  zone: string;
  machine_type: string;
  image: string;
  disk_gb: number;
  disk_type: string;
  gpu?: string;
  gpu_count?: number;
  spot: boolean;
  stop_after_hours?: number;
  public_address: boolean;
  ssh_key?: string;
  profile?: string;
}

export interface CloudMachinePrice {
  currency: string;
  hourly: number;
  monthly: number;
  until_stop: number | null;
  lines: Array<{ label: string; hourly: number }>;
  not_counted: string[];
}

export interface CloudMachineProfile {
  id: string;
  name: string;
  description: string;
  machine_type: string;
  gpu: string;
  disk_gb: number;
  disk_type: string;
  image: string;
  port: number;
}

export interface CloudMachineOptions {
  project: string;
  zones: string[];
  images: Array<{ id: string; name: string }>;
  profiles: CloudMachineProfile[];
  machine_types: Array<{ name: string; cpus: number; memory_gb: number; gpu: string | null }>;
  gpus: Array<{ name: string; label: string; most: number }>;
  quotas: Array<{ metric: string; used: number; limit: number }>;
}

export interface CloudMachineChange {
  name: string;
  project: string;
  zone: string;
  status: 'succeeded' | 'running';
  open_with: string | null;
}

export interface CloudGcpInstancesResponse {
  configured: boolean;
  /** Why the list is not whole. */
  problem: string | null;
  instances: CloudGcpInstance[];
}

export interface CloudDeployJob {
  id: string;
  organization_id: string;
  project_id: string | null;
  provider: string;
  resource_name: string;
  action: string;
  status: string;
  created_at: string;
  updated_at: string;
}

/** How far agents go in the browser Kepler opens for them. */
export type BrowserLevel = 'look' | 'ask' | 'act';

export interface BrowserPluginState {
  level: BrowserLevel;
  sites: string[];
  cookies: Array<{ site: string; count: number }>;
  open: boolean;
  url: string;
  title: string;
  steps: Array<{ at: string; what: string; done: boolean }>;
}
