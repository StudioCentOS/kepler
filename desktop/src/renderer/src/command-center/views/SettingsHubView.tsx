import { useEffect, type ReactElement } from 'react';
import { LogOut } from 'lucide-react';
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
import { AccountEnd } from '../components/AccountEnd';
import { PushNotifications } from '../components/PushNotifications';
import { LanguageSetting } from '../components/LanguageSetting';
import { StatePill, Surface, SurfaceRow } from '../components/Surface';
import type { MissionRuntimeBridge } from '../missionRuntimeTypes';
import { Advanced, AutonomyGate, ModelTools } from './ModelTools';
import { useModelNow } from '../components/ChatModelNow';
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
  onGovernanceOpen?: (open: boolean) => void;
  runtime: MissionRuntimeBridge;
  onOpenHerdrClis: () => void;
  onLogout?: () => void;
  onRefresh: () => Promise<void>;
  onToast: (msg: string) => void;
}

/** A badge whose text and tone come from a diagnosis; the reason is its tooltip and is also shown in the view. */
function DiagnosticBadge({ diagnosis }: { diagnosis: Diagnosis }): ReactElement {
  const state = ({ ok: 'ok', accent: 'ok', warn: 'warn', danger: 'bad', neutral: 'off' } as const)[diagnosis.tone];
  return <StatePill state={state} title={diagnosis.reason}>{diagnosis.label}</StatePill>;
}

export function SettingsHubView({
  activeTab,
  onTabChange,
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
  onGovernanceOpen,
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
  const routes = describeRoutes(runtime.storageStats?.llm.configuredModelRoutes ?? 0, useModelNow());

  const governance = activeTab === 'governance';
  useEffect(() => {
    if (!governance) return undefined;
    onGovernanceOpen?.(true);
    return () => onGovernanceOpen?.(false);
  }, [governance, onGovernanceOpen]);

  const contentBody = (
    <>
      {activeTab === 'appearance' && (
        <div className="kp-settings-shell">
          <Surface
            title={currentUser.name}
            note={`${organizationName} · ${currentUser.role}`}
            side={onLogout && (
              <button type="button" className="cc-btn cc-btn-sm" onClick={onLogout}>
                <LogOut size={13} aria-hidden="true" />
                <span>Sign out</span>
              </button>
            )}
          />

          <LanguageSetting />

          <ThemeStudioView activeThemeId={themeId} onSelectTheme={onSelectTheme} />

          {!desktop && <PushNotifications onToast={onToast} />}

          <WorkspaceToolsView desktop={desktop} section="updates" hideHeader />

          {onLogout && <AccountEnd email={currentUser.email} onGone={onLogout} />}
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
          <Advanced title="Repositories of every project">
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
          </Advanced>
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
          <DocumentsGovernanceView
            mode="governance"
            allowedGovTabs={['team', 'policies', 'audit']}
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
          <Advanced title="Decisions, security scans and traces">
            <GovernorView
              section="governance"
              hideHeader
              projects={projects}
              verticals={verticals}
              currentUser={currentUser}
              onRefresh={onRefresh}
              onToast={onToast}
            />
          </Advanced>
        </div>
      )}

      {activeTab === 'runtime' && (
        <div className="kp-settings-shell">
          <Surface title="Background work" note={daemon.reason} side={<DiagnosticBadge diagnosis={daemon} />}>
            <ul className="kp-sf-rows">
              <SurfaceRow title="Mandates" note={`${activeMandatesCount} active of ${(runtime.mandates ?? []).length}`}>
                <button type="button" className="cc-btn cc-btn-sm" onClick={runtime.onOpenMandates}>Manage</button>
              </SurfaceRow>
              <SurfaceRow title="Cycles done" note="Each one is recorded once, also after a restart">
                <b className="cc-num">{runtime.daemonState?.processedIdempotencyKeysCount ?? 0}</b>
              </SurfaceRow>
              <SurfaceRow title="Recovery" note="Looks for work a crash left half done">
                <button type="button" className="cc-btn cc-btn-sm" disabled={runtime.busy} onClick={() => void runtime.onCrashRecovery()}>Check now</button>
              </SurfaceRow>
              <SurfaceRow title="Agents and command lines" note="The programs Kepler can start on this computer">
                <button type="button" className="cc-btn cc-btn-sm" onClick={onOpenHerdrClis}>Open</button>
              </SurfaceRow>
            </ul>
            {runtime.canGovern && (
              <div className="kp-sf-line kp-sf-foot">
                <p>{runtime.daemonState?.enabled ? 'Pause stops new cycles. Work already started goes on to its end.' : activeMandatesCount === 0 ? 'Turned on, it waits: there is no active mandate to run yet.' : `Turned on, it starts ${activeMandatesCount === 1 ? 'the active mandate' : `the ${activeMandatesCount} active mandates`} on schedule, without asking each time.`}</p>
                <button
                  type="button"
                  className="cc-btn cc-btn-primary cc-btn-sm"
                  disabled={runtime.busy}
                  onClick={() => void runtime.onDaemonControl({ enabled: !runtime.daemonState?.enabled })}
                >
                  {runtime.daemonState?.enabled ? 'Pause' : 'Turn on'}
                </button>
                <button
                  type="button"
                  className="cc-btn cc-btn-sm"
                  disabled={runtime.busy}
                  onClick={() => void runtime.onDaemonControl({ action: 'tick', forceDue: true })}
                >
                  Run one cycle now
                </button>
              </div>
            )}
          </Surface>

          <Surface title="Server" note="What this Kepler is running on">
            <ul className="kp-sf-rows">
              <SurfaceRow title="Live updates" note={realtime.reason}>
                <DiagnosticBadge diagnosis={realtime} />
              </SurfaceRow>
              {runtime.storageStats && (
                <>
                  <SurfaceRow title="Database" note={`${runtime.storageStats.storage.auditRows ?? 0} events · ${runtime.storageStats.storage.streamTurns ?? 0} chat turns`}>
                    <StatePill state="ok">{runtime.storageStats.storage.engine === 'postgres' ? 'PostgreSQL' : runtime.storageStats.storage.engine}</StatePill>
                  </SurfaceRow>
                  <SurfaceRow title="Models" note={routes.reason}>
                    <DiagnosticBadge diagnosis={routes} />
                    {routes.opensModels && (
                      <button type="button" className="cc-btn cc-btn-sm" onClick={() => onTabChange('models')}>Open Models</button>
                    )}
                  </SurfaceRow>
                  <SurfaceRow title="Gemini key">
                    <StatePill state={runtime.storageStats.llm.geminiConfigured ? 'ok' : 'off'}>{runtime.storageStats.llm.geminiConfigured ? 'Set' : 'Not set'}</StatePill>
                  </SurfaceRow>
                  <SurfaceRow title="Vault key" note="Encrypts the saved credentials (AES-256-GCM)">
                    <StatePill state={runtime.storageStats.vaultKeyMode === 'persistent' ? 'ok' : 'bad'}>
                      {runtime.storageStats.vaultKeyMode === 'persistent' ? 'Kept on disk' : 'Lost at restart'}
                    </StatePill>
                  </SurfaceRow>
                  {runtime.storageStats.mcpStdioPool && (
                    <SurfaceRow title="Local MCP servers" note={`${runtime.storageStats.mcpStdioPool.entries.length} known`}>
                      <span className="cc-num">{runtime.storageStats.mcpStdioPool.activeConnections} of {runtime.storageStats.mcpStdioPool.maxConnections} open</span>
                    </SurfaceRow>
                  )}
                </>
              )}
            </ul>
            {runtime.storageStats && (
              <details className="kp-sf-more">
                <summary>Where the data is</summary>
                <p className="kp-sf-none cc-mono">{runtime.storageStats.storage.dbPath}</p>
              </details>
            )}
          </Surface>

          <WorkspaceToolsView desktop={desktop} section="github_docker" hideHeader />
          <Advanced title="Autonomy gate and repository signals">
            <AutonomyGate onToast={onToast} />
          </Advanced>
        </div>
      )}
    </>
  );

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
