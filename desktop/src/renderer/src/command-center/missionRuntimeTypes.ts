import type { FormEvent } from 'react';
import type {
  Agent,
  AgentSkill,
  AutonomousMandate,
  CapabilityRegistryEntry,
  ClosedLoopWorkflow,
  DaemonRuntimeState,
  HerdrCliProfile,
  HerdrMachine,
  HerdrRoutingRecommendation,
  HerdrRuntimeStatus,
  HerdrSession,
  PortfolioReadinessReport,
  PortfolioSignal,
} from '../../../shared/commandCenter';
import type {
  InstalledMcpServer,
  InstalledPlugin,
  RepoStudyReportRecord,
} from '../../../shared/storeCatalog';
import type { PendingAction } from './apiClient';

export interface MissionRuntimeBridge {
  busy: boolean;
  canManage: boolean;
  canGovern: boolean;
  canApprove: boolean;
  herdrCatalog: HerdrCliProfile[];
  herdrRuntime: HerdrRuntimeStatus | null;
  herdrMachines: HerdrMachine[];
  herdrSessions: HerdrSession[];
  herdrAgents: Agent[];
  activePtyCount: number;
  verticalCliBindings: Record<string, string>;
  governorSkills: AgentSkill[];
  governorCapabilities: CapabilityRegistryEntry[];
  storeMcpServers: InstalledMcpServer[];
  storePlugins: InstalledPlugin[];
  repoStudyReports: RepoStudyReportRecord[];
  realtimeConnected: boolean;
  /** Phase, failed attempts and last error of the live stream; absent until the stream client reports them. */
  realtime?: { phase?: string; attempt?: number; lastError?: string } | null;
  storageStats: {
    storage: { engine: 'postgres' | 'sqlite-wal' | 'json-fallback'; dbPath: string; auditRows: number; streamTurns: number };
    realtime: { connectedClients: number };
    llm: { geminiConfigured: boolean; configuredModelRoutes: number };
    vaultKeyMode?: 'persistent' | 'ephemeral';
    mcpStdioPool?: {
      activeConnections: number;
      maxConnections: number;
      entries: Array<{ serverId: string; command: string; toolCount: number; lastUsedAt: string }>;
    };
    hostWorkspaceEnabled: boolean;
  } | null;
  daemonState: (DaemonRuntimeState & { processedIdempotencyKeysCount: number }) | null;
  mandates: AutonomousMandate[];
  readiness: PortfolioReadinessReport | null;
  signals: PortfolioSignal[];
  workflows: ClosedLoopWorkflow[];
  /** Asked in chat and waiting for a yes or a no, from every project. */
  pendingActions?: PendingAction[];
  selectedPlanIdForRoute: string;
  setSelectedPlanIdForRoute: (planId: string) => void;
  planRoutingPreview: HerdrRoutingRecommendation[];
  gridVerticalId: string;
  setGridVerticalId: (verticalId: string) => void;
  gridCliId: string;
  setGridCliId: (cliId: string) => void;
  /** The model for the chosen CLI; empty means the CLI's default. */
  gridModel: string;
  setGridModel: (model: string) => void;
  gridPrompt: string;
  setGridPrompt: (prompt: string) => void;
  broadcastText: string;
  setBroadcastText: (text: string) => void;
  tileInputs: Record<string, string>;
  setTileInputs: (
    updater: Record<string, string> | ((prev: Record<string, string>) => Record<string, string>),
  ) => void;
  onSpawnParallelSquad: () => Promise<void>;
  onSpawnCustomGridPane: (e: FormEvent) => Promise<void>;
  onBroadcastAllPanes: (e: FormEvent) => Promise<void>;
  onStopAllPanes: () => Promise<void>;
  onSendTilePrompt: (e: FormEvent, session: HerdrSession) => Promise<void>;
  onStopSession: (sessionId: string) => Promise<void>;
  onCollectEvidence: (session: HerdrSession) => Promise<void>;
  onRoutePlanToHerdr: (planId: string, spawnSessions: boolean) => Promise<void>;
  onRegisterHerdrCli: (cliId: string) => Promise<void>;
  onFocusHerdrSession: (session: HerdrSession) => void;
  onFocusGridSession: (session: HerdrSession) => void;
  onAuthorizeWorkflow: (workflowId: string, decision: 'approve' | 'reject') => Promise<void>;
  onOpenMissionItem: (kind: 'workflow' | 'plan' | 'chat', id: string) => void;
  onOpenMandates: () => void;
  onDaemonControl: (body: { enabled?: boolean; action?: 'tick'; forceDue?: boolean }) => Promise<void>;
  onCrashRecovery: () => Promise<void>;
  onRefreshMission: () => Promise<void>;
  onRefreshStore: () => Promise<void>;
}
