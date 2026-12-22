import type { ReactElement } from 'react';
import { Activity, Cpu, FolderKanban, LogOut, Palette, ShieldCheck, X } from 'lucide-react';
import type {
  AuditEvent,
  BudgetLimit,
  EngineeringVertical,
  GovernancePolicy,
  IntegrationPublic,
  KnowledgeDocument,
  MemoryEntry,
  ModelRoute,
  Project,
  Repository,
  Task,
  UserPublic,
} from '../../../../shared/commandCenter';
import { StepStateBadge } from '../components/UiStates';
import type { MissionRuntimeBridge } from '../missionRuntimeTypes';
import { Advanced, AutonomyGate, ModelTools } from './ModelTools';
import { describeDaemon, describeRealtime, describeRoutes, type Diagnosis } from '../runtimeDiagnostics';
import type { AutCirThemeId } from '../themes';
import { BenchView } from './BenchView';
import { DocumentsGovernanceView } from './DocumentsGovernanceView';
import { GovernorView } from './GovernorView';
import { ProjectsReposView } from './ProjectsReposView';
import { ThemeStudioView } from './ThemeStudioView';
import { WorkspaceToolsView } from './WorkspaceToolsView';

export type SettingsHubTab = 'appearance' | 'projects' | 'models' | 'governance' | 'runtime';

interface SettingsHubViewProps {
  activeTab: SettingsHubTab;
  onTabChange: (tab: SettingsHubTab) => void;
  variant?: 'page' | 'dialog';
  onClose?: () => void;
  desktop: boolean;
  organizationName: string;
  currentUser: UserPublic;
  themeId: AutCirThemeId;
  onSelectTheme: (themeId: AutCirThemeId) => void;
  focusedProjectId?: string;
  tasks: Task[];
  onProjectAction: (projectId: string, action: 'mission_control' | 'workflows' | 'brain') => void;
  projects: Project[];
  repositories: Repository[];
  verticals: EngineeringVertical[];
  documents: KnowledgeDocument[];
  memoryEntries: MemoryEntry[];
  modelRoutes: ModelRoute[];
  members: UserPublic[];
  integrations: IntegrationPublic[];
  policies: GovernancePolicy[];
  budgets: BudgetLimit[];
  auditLogs: AuditEvent[];
  runtime: MissionRuntimeBridge;
  onOpenHerdrClis: () => void;
  onLogout?: () => void;
  onRefresh: () => Promise<void>;
  onToast: (msg: string) => void;
}

const TAB_TITLES: Record<SettingsHubTab, string> = {
  appearance: 'Appearance',
  projects: 'Projects',
  models: 'Models & Keys',
  governance: 'Team & Governance',
  runtime: 'Runtime',
};

/** A badge whose text and tone come from a diagnosis; the reason is its tooltip and is also shown in the view. */
function DiagnosticBadge({ diagnosis }: { diagnosis: Diagnosis }): ReactElement {
  return (
    <span className={`kp-step-badge kp-step-badge--${diagnosis.tone}`} title={diagnosis.reason}>
      <span>{diagnosis.label}</span>
    </span>
  );
}

export function SettingsHubView({
  activeTab,
  onTabChange,
  variant = 'page',
  onClose,
  desktop,
  organizationName,
  currentUser,
  themeId,
  onSelectTheme,
  focusedProjectId,
  tasks,
  onProjectAction,
  projects,
  repositories,
  verticals,
  documents,
  memoryEntries,
  modelRoutes,
  members,
  integrations,
  policies,
  budgets,
  auditLogs,
  runtime,
  onOpenHerdrClis,
  onLogout,
  onRefresh,
  onToast,
}: SettingsHubViewProps): ReactElement {
  // The server can answer without mandates (an older build, a failed load): the dialog must still open.
  const activeMandatesCount = (runtime.mandates ?? []).filter((m) => m.status === 'active').length;
  const daemon = describeDaemon(runtime.daemonState);
  const realtime = describeRealtime(runtime.realtimeConnected, runtime.realtime);
  const routes = describeRoutes(runtime.storageStats?.llm.configuredModelRoutes ?? 0);

  const contentBody = (
    <>
      {activeTab === 'appearance' && (
        <div className="kp-settings-shell">
          <section className="cc-panel" aria-label="Workspace identity">
            <div className="cc-panel-head">
              <div>
                <h2 className="cc-panel-title">Workspace &amp; Account</h2>
                <span className="cc-panel-sub">
                  {organizationName} · Signed in as {currentUser.name} (<span className="cc-mono">{currentUser.role}</span>)
                </span>
              </div>
              {/* The dialog already has Sign out in its menu; the page has no menu, so it keeps this one. */}
              {onLogout && variant !== 'dialog' && (
                <button type="button" className="cc-btn cc-btn-sm" onClick={onLogout}>
                  <LogOut size={13} aria-hidden="true" />
                  <span>Sign out</span>
                </button>
              )}
            </div>
          </section>

          <ThemeStudioView activeThemeId={themeId} onSelectTheme={onSelectTheme} />

          <WorkspaceToolsView desktop={desktop} section="updates" hideHeader />
        </div>
      )}

      {activeTab === 'projects' && (
        <div className="kp-settings-projects" key={focusedProjectId ?? 'projects'}>
          <ProjectsReposView
            mode="projects"
            hideHeader
            projects={projects}
            focusedProjectId={focusedProjectId}
            onProjectAction={onProjectAction}
            repositories={repositories}
            tasks={tasks}
            documents={documents}
            members={members}
            verticals={verticals}
            onRefresh={onRefresh}
            onToast={onToast}
          />
          <ProjectsReposView
            mode="repositories"
            hideHeader
            projects={projects}
            focusedProjectId={focusedProjectId}
            onProjectAction={onProjectAction}
            repositories={repositories}
            tasks={tasks}
            documents={documents}
            members={members}
            verticals={verticals}
            onRefresh={onRefresh}
            onToast={onToast}
          />
        </div>
      )}

      {activeTab === 'models' && (
        <div className="kp-settings-shell">
          <DocumentsGovernanceView
            mode="governance"
            forcedGovTab="router"
            hideGovTabs
            hideHeader
            documents={documents}
            memoryEntries={memoryEntries}
            verticals={verticals}
            modelRoutes={modelRoutes}
            projects={projects}
            repositories={repositories}
            members={members}
            integrations={integrations}
            policies={policies}
            budgets={budgets}
            auditLogs={auditLogs}
            currentUser={currentUser}
            onRefresh={onRefresh}
            onToast={onToast}
          />
          <Advanced title="Address and evaluation of each model">
            <GovernorView
              section="models"
              hideHeader
              projects={projects}
              verticals={verticals}
              currentUser={currentUser}
              onRefresh={onRefresh}
              onToast={onToast}
            />
          </Advanced>
          <Advanced title="Scores of the models tried here">
            <BenchView embedded />
          </Advanced>
          <Advanced title="Remote endpoints, health probe and model comparison">
            <ModelTools canGovern={['owner', 'admin', 'devops'].includes(currentUser.role)} onToast={onToast} />
          </Advanced>
        </div>
      )}

      {activeTab === 'governance' && (
        <div className="kp-settings-shell">
          <GovernorView
            section="governance"
            hideHeader
            projects={projects}
            verticals={verticals}
            currentUser={currentUser}
            onRefresh={onRefresh}
            onToast={onToast}
          />
          <DocumentsGovernanceView
            mode="governance"
            allowedGovTabs={['policies', 'audit', 'team']}
            hideHeader
            documents={documents}
            memoryEntries={memoryEntries}
            verticals={verticals}
            modelRoutes={modelRoutes}
            projects={projects}
            repositories={repositories}
            members={members}
            integrations={integrations}
            policies={policies}
            budgets={budgets}
            auditLogs={auditLogs}
            currentUser={currentUser}
            onRefresh={onRefresh}
            onToast={onToast}
          />
        </div>
      )}

      {activeTab === 'runtime' && (
        <div className="kp-settings-shell">
          <section className="cc-panel" aria-label="Continuity Daemon and Crash Recovery">
            <div className="cc-panel-head">
              <div>
                <h2 className="cc-panel-title">Autonomous Continuity Daemon</h2>
                <span className="cc-panel-sub">
                  Background mandate scheduler, signal detector, and workspace recovery supervisor
                </span>
              </div>
              <DiagnosticBadge diagnosis={daemon} />
            </div>
            <div className="cc-panel-body cc-stack-md">
              <p className="cc-panel-sub">{daemon.reason}</p>
              <div className="cc-kpi-grid">
                <div className="cc-kpi">
                  <div className="cc-kpi-label">Active Mandates</div>
                  <div className="cc-kpi-value cc-num">{activeMandatesCount}</div>
                  <div className="cc-kpi-sub cc-num">{(runtime.mandates ?? []).length} total configured</div>
                </div>
                <div className="cc-kpi">
                  <div className="cc-kpi-label">Processed Keys</div>
                  <div className="cc-kpi-value cc-num">
                    {runtime.daemonState?.processedIdempotencyKeysCount ?? 0}
                  </div>
                  <div className="cc-kpi-sub">Idempotent cycles recorded</div>
                </div>
                <div className="cc-kpi">
                  <div className="cc-kpi-label">Realtime SSE</div>
                  <div className="cc-kpi-value">{realtime.label}</div>
                  <div className="cc-kpi-sub">{realtime.reason}</div>
                  <div className="cc-kpi-sub cc-num">
                    {runtime.storageStats?.realtime.connectedClients ?? 0} active stream client(s)
                  </div>
                </div>
                <div className="cc-kpi">
                  <div className="cc-kpi-label">Storage Engine</div>
                  <div className="cc-kpi-value cc-mono">
                    {runtime.storageStats?.storage.engine ?? 'sqlite-wal'}
                  </div>
                  <div className="cc-kpi-sub cc-num">
                    {runtime.storageStats?.storage.auditRows ?? 0} audit rows ·{' '}
                    {runtime.storageStats?.storage.streamTurns ?? 0} turns
                  </div>
                </div>
              </div>

              <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                {runtime.canGovern && (
                  <>
                    <button
                      type="button"
                      className="cc-btn cc-btn-primary cc-btn-sm"
                      disabled={runtime.busy}
                      onClick={() =>
                        void runtime.onDaemonControl({ enabled: !runtime.daemonState?.enabled })
                      }
                    >
                      {runtime.daemonState?.enabled ? 'Pause Daemon' : 'Enable Daemon'}
                    </button>
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm"
                      disabled={runtime.busy}
                      onClick={() => void runtime.onDaemonControl({ action: 'tick', forceDue: true })}
                    >
                      Run Tick Now
                    </button>
                  </>
                )}
                <button
                  type="button"
                  className="cc-btn cc-btn-sm"
                  disabled={runtime.busy}
                  onClick={() => void runtime.onCrashRecovery()}
                >
                  Run Crash Recovery Check
                </button>
                <button
                  type="button"
                  className="cc-btn cc-btn-sm"
                  onClick={runtime.onOpenMandates}
                >
                  Manage Mandates
                </button>
                <button
                  type="button"
                  className="cc-btn cc-btn-sm"
                  onClick={onOpenHerdrClis}
                >
                  Custom Agents &amp; Herdr CLIs
                </button>
              </div>
            </div>
          </section>

          {runtime.storageStats && (
            <section className="cc-panel" aria-label="Host runtime telemetry">
              <div className="cc-panel-head">
                <div>
                  <h2 className="cc-panel-title">Server Runtime &amp; Vault Security</h2>
                  <span className="cc-panel-sub">
                    LLM configuration, vault encryption mode, and stdio MCP pool
                  </span>
                </div>
              </div>
              <div className="cc-panel-body">
                <div className="cc-row-list">
                  <div className="cc-row-item">
                    <div>
                      <div className="cc-row-title">LLM Gateway</div>
                      <div className="cc-row-meta cc-num">{routes.reason}</div>
                    </div>
                    <div style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap' }}>
                      <DiagnosticBadge diagnosis={routes} />
                      {routes.opensModels && (
                        <button type="button" className="cc-btn cc-btn-sm" onClick={() => onTabChange('models')}>
                          Open Models &amp; Keys
                        </button>
                      )}
                      <StepStateBadge
                        status={runtime.storageStats.llm.geminiConfigured ? 'verified' : 'waiting_machine'}
                        detail={runtime.storageStats.llm.geminiConfigured ? 'Gemini Configured' : 'API Key Missing'}
                      />
                    </div>
                  </div>
                  <div className="cc-row-item">
                    <div>
                      <div className="cc-row-title">Vault Master Key Mode</div>
                      <div className="cc-row-meta">AES-256-GCM credential encryption</div>
                    </div>
                    <StepStateBadge
                      status={runtime.storageStats.vaultKeyMode === 'persistent' ? 'verified' : 'waiting_machine'}
                      detail={runtime.storageStats.vaultKeyMode ?? 'ephemeral'}
                    />
                  </div>
                  {runtime.storageStats.mcpStdioPool && (
                    <div className="cc-row-item">
                      <div>
                        <div className="cc-row-title">MCP Stdio Pool</div>
                        <div className="cc-row-meta cc-num">
                          {runtime.storageStats.mcpStdioPool.activeConnections} /{' '}
                          {runtime.storageStats.mcpStdioPool.maxConnections} active connection(s)
                        </div>
                      </div>
                      <StepStateBadge
                        status="verified"
                        detail={`${runtime.storageStats.mcpStdioPool.entries.length} entries`}
                      />
                    </div>
                  )}
                </div>
                <details className="cc-advanced">
                  <summary>Advanced diagnostics</summary>
                  <div className="cc-row-item">
                    <div>
                      <div className="cc-row-title">Database Path</div>
                      <div className="cc-row-meta cc-mono">{runtime.storageStats.storage.dbPath}</div>
                    </div>
                  </div>
                </details>
              </div>
            </section>
          )}

          <WorkspaceToolsView desktop={desktop} section="github_docker" hideHeader />
          <Advanced title="Autonomy gate and repository signals">
            <AutonomyGate onToast={onToast} />
          </Advanced>
        </div>
      )}
    </>
  );

  if (variant === 'dialog') {
    return (
      <>
        <nav className="kp-settings-nav" aria-label="Settings sections">
          <div className="kp-settings-nav-title">Settings</div>
          <button
            type="button"
            className={`kp-ag-nav-row ${activeTab === 'appearance' ? 'active' : ''}`}
            onClick={() => onTabChange('appearance')}
          >
            <span className="kp-ag-nav-row-left">
              <Palette size={15} aria-hidden="true" />
              <span className="kp-ag-nav-row-label">Appearance</span>
            </span>
          </button>
          <button
            type="button"
            className={`kp-ag-nav-row ${activeTab === 'projects' ? 'active' : ''}`}
            onClick={() => onTabChange('projects')}
          >
            <span className="kp-ag-nav-row-left">
              <FolderKanban size={15} aria-hidden="true" />
              <span className="kp-ag-nav-row-label">Projects</span>
            </span>
            <span className="kp-ag-sidebar-meta cc-num">{projects.length}</span>
          </button>
          <button
            type="button"
            className={`kp-ag-nav-row ${activeTab === 'models' ? 'active' : ''}`}
            onClick={() => onTabChange('models')}
          >
            <span className="kp-ag-nav-row-left">
              <Cpu size={15} aria-hidden="true" />
              <span className="kp-ag-nav-row-label">Models &amp; Keys</span>
            </span>
            {modelRoutes.some((route) => route.configured) && <span className="kp-ag-sidebar-meta cc-num">{modelRoutes.filter((route) => route.configured).length}</span>}
          </button>
          <button
            type="button"
            className={`kp-ag-nav-row ${activeTab === 'governance' ? 'active' : ''}`}
            onClick={() => onTabChange('governance')}
          >
            <span className="kp-ag-nav-row-left">
              <ShieldCheck size={15} aria-hidden="true" />
              <span className="kp-ag-nav-row-label">Team &amp; Governance</span>
            </span>
            <span className="kp-ag-sidebar-meta cc-num">{members.length}</span>
          </button>
          <button
            type="button"
            className={`kp-ag-nav-row ${activeTab === 'runtime' ? 'active' : ''}`}
            onClick={() => onTabChange('runtime')}
          >
            <span className="kp-ag-nav-row-left">
              <Activity size={15} aria-hidden="true" />
              <span className="kp-ag-nav-row-label">Runtime</span>
            </span>
          </button>

          {onLogout && (
            <div className="kp-settings-nav-foot">
              <button type="button" className="kp-ag-nav-row" onClick={onLogout}>
                <span className="kp-ag-nav-row-left">
                  <LogOut size={15} aria-hidden="true" />
                  <span className="kp-ag-nav-row-label">Sign out</span>
                </span>
              </button>
            </div>
          )}
        </nav>

        <div className="kp-settings-body">
          <div className="kp-settings-body-head">
            <h2 className="kp-ag-cust-title">{TAB_TITLES[activeTab]}</h2>
            {onClose && (
              <button
                type="button"
                className="ag-icon-btn kp-topbar-btn"
                aria-label="Close settings (Esc)"
                title="Close settings (Esc)"
                onClick={onClose}
              >
                <X size={16} aria-hidden="true" />
              </button>
            )}
          </div>
          <div className="kp-settings-body-scroll">{contentBody}</div>
        </div>
      </>
    );
  }

  return (
    <div className="kp-ag-cust-page">
      <header className="kp-ag-cust-header">
        <h1 className="kp-ag-cust-title">Settings</h1>
        <div className="kp-ag-segmented" role="tablist" aria-label="Settings sections">
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === 'appearance'}
            className={`kp-ag-seg-btn ${activeTab === 'appearance' ? 'active' : ''}`}
            onClick={() => onTabChange('appearance')}
          >
            Appearance
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === 'projects'}
            className={`kp-ag-seg-btn ${activeTab === 'projects' ? 'active' : ''}`}
            onClick={() => onTabChange('projects')}
          >
            Projects ({projects.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === 'models'}
            className={`kp-ag-seg-btn ${activeTab === 'models' ? 'active' : ''}`}
            onClick={() => onTabChange('models')}
          >
            Models
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === 'governance'}
            className={`kp-ag-seg-btn ${activeTab === 'governance' ? 'active' : ''}`}
            onClick={() => onTabChange('governance')}
          >
            Team ({members.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === 'runtime'}
            className={`kp-ag-seg-btn ${activeTab === 'runtime' ? 'active' : ''}`}
            onClick={() => onTabChange('runtime')}
          >
            Runtime
          </button>
        </div>
      </header>
      {contentBody}
    </div>
  );
}
