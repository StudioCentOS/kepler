import { WORKSPACE_AUTO_UPDATE_KEY } from '../../../../shared/workspaceTools';
import { OpenVsxCatalog } from './OpenVsxCatalog';
import { useId, useState, type FormEvent } from 'react';
import { Surface } from '../components/Surface';
import { api } from '../apiClient';
import { ConfirmDialog, ErrorStateCard } from '../components/UiStates';
import type { DockerContainer, GitHubWorkspace, WorkspaceUpdateInfo } from '../../../../shared/workspaceTools';

function githubUrl(value: string): string | undefined {
  try {
    const url = new URL(value);
    return url.origin === 'https://github.com' && !url.username && !url.password ? url.href : undefined;
  } catch {
    return undefined;
  }
}

function GitHubItems({ title, items }: { title: string; items: { label: string; state: string; url: string }[] }) {
  return (
    <section>
      <h3 className="kp-market-section-title">{title}</h3>
      {items.length ? (
        <ul className="vdo-workspace-items">
          {items.map(({ label, state, url }) => (
            <li key={url}>
              <a href={githubUrl(url)} target="_blank" rel="noreferrer">{label}</a>
              <span className="cc-mono cc-row-meta">{state}</span>
            </li>
          ))}
        </ul>
      ) : <p className="cc-row-meta">No results.</p>}
    </section>
  );
}

export interface WorkspaceToolsViewProps {
  desktop: boolean;
  section?: 'all' | 'updates' | 'github_docker' | 'catalogs';
  hideHeader?: boolean;
}

export function WorkspaceToolsView({
  desktop,
  section = 'all',
  hideHeader = false,
}: WorkspaceToolsViewProps) {
  const [autoUpdate, setAutoUpdate] = useState(() => {
    try { return window.localStorage.getItem(WORKSPACE_AUTO_UPDATE_KEY) === 'true'; }
    catch { return false; }
  });
  const [updates, setUpdates] = useState<WorkspaceUpdateInfo>();
  const [updateMessage, setUpdateMessage] = useState('');
  const [installingUpdate, setInstallingUpdate] = useState(false);

  const [pendingConfirm, setPendingConfirm] = useState<{
    title: string;
    description: string;
    confirmLabel: string;
    tone?: 'default' | 'danger';
    action: () => Promise<void>;
  } | null>(null);

  async function installUpdate(version: string) {
    setInstallingUpdate(true);
    try {
      const result = await window.kepler?.installWorkspaceUpdate?.(version);
      if (result) setUpdateMessage(`Kepler ${result.version} installed. Quit and reopen Kepler when ready.`);
    } catch (error) {
      setUpdateMessage(error instanceof Error ? error.message : 'Could not verify the update.');
    } finally { setInstallingUpdate(false); }
  }

  async function checkUpdates() {
    setUpdates(undefined);
    setUpdateMessage('Checking GitHub Releases…');
    try {
      const result = await api.checkWorkspaceUpdate();
      setUpdates(result);
      setUpdateMessage(result.update ? 'An update is available.' : `No newer release found for ${result.current}.`);
    } catch (error) {
      setUpdateMessage(error instanceof Error ? error.message : 'Update check failed.');
    }
  }

  const repositoryId = useId();
  const [repository, setRepository] = useState('');
  const [github, setGitHub] = useState<GitHubWorkspace>();
  const [githubBusy, setGitHubBusy] = useState(false);
  const [githubError, setGitHubError] = useState('');
  const [containers, setContainers] = useState<DockerContainer[]>();
  const [dockerBusy, setDockerBusy] = useState(false);
  const [dockerError, setDockerError] = useState('');
  const [logs, setLogs] = useState<{ name: string; text: string }>();

  async function loadGitHub(event: FormEvent) {
    event.preventDefault();
    setGitHub(undefined);
    setGitHubBusy(true);
    setGitHubError('');
    try {
      setGitHub(await api.getWorkspaceGitHub(repository.trim()));
    } catch (error) {
      setGitHubError(String(error instanceof Error ? error.message : error));
    } finally {
      setGitHubBusy(false);
    }
  }

  async function useDocker(task: () => Promise<void>) {
    setDockerBusy(true);
    setDockerError('');
    try {
      await task();
    } catch (error) {
      setDockerError(String(error instanceof Error ? error.message : error));
    } finally {
      setDockerBusy(false);
    }
  }

  async function refreshContainers() {
    setContainers((await api.getDockerContainers()).containers);
  }

  const showGithubDocker = section === 'all' || section === 'github_docker';
  const showCatalogs = section === 'all' || section === 'catalogs';
  const showUpdates = section === 'all' || section === 'updates';

  return (
    <div className={hideHeader ? 'cc-stack-md vdo-workspace-tools-view' : 'kp-view-page vdo-workspace-tools-view'}>
      {!hideHeader && (
        <header className="kp-view-header">
          <div>
            <h1 className="kp-view-title">GitHub &amp; Docker</h1>
            <p className="kp-view-subtitle">Inspect local GitHub activity, MCP servers, OpenVSX extensions, updates, and Docker containers.</p>
          </div>
        </header>
      )}
      {!desktop ? (
        <Surface
          title={section === 'updates' ? 'Updates' : 'GitHub and Docker of this computer'}
          note={section === 'updates' ? 'The desktop app looks for them. In the browser, reload the page after an update.' : 'Open the Kepler desktop app to use them.'}
        />
      ) : (
        <>
          {showGithubDocker && (
            <section className="cc-panel" aria-labelledby="vdo-github-heading">
              <div className="cc-panel-head">
                <div>
                  <h2 id="vdo-github-heading" className="cc-panel-title">Local GitHub CLI</h2>
                  <span className="cc-panel-sub">Query pull requests, issues, and GitHub Actions for any accessible repository.</span>
                </div>
              </div>
              <div className="cc-panel-body cc-stack-md">
                <form onSubmit={(event) => void loadGitHub(event)}>
                  <label className="cc-label" htmlFor={repositoryId}>Repository</label>
                  <div className="vdo-workspace-actions">
                    <input
                      id={repositoryId}
                      value={repository}
                      onChange={(event) => setRepository(event.target.value)}
                      className="cc-input"
                      placeholder="owner/repository"
                      required
                      maxLength={140}
                    />
                    <button className="cc-btn cc-btn-primary kp-touch-btn" disabled={githubBusy}>Open</button>
                  </div>
                </form>
                {githubBusy && <p className="cc-row-meta" role="status">Loading GitHub activity...</p>}
                {githubError && <ErrorStateCard message={githubError} onRetry={() => setGitHubError('')} retryLabel="Dismiss" />}
                {github && (
                  <div className="cc-stack-md">
                    <a href={githubUrl(github.repository.url)} target="_blank" rel="noreferrer" className="cc-mono">
                      {github.repository.nameWithOwner}
                    </a>
                    {github.repository.description && <p className="cc-row-meta">{github.repository.description}</p>}
                    <GitHubItems title="Pull requests" items={github.pulls.map((item) => ({ ...item, label: `#${item.number} ${item.title}` }))} />
                    {github.repository.hasIssuesEnabled
                      ? <GitHubItems title="Issues" items={github.issues.map((item) => ({ ...item, label: `#${item.number} ${item.title}` }))} />
                      : <p className="cc-row-meta">Issues are disabled for this repository.</p>}
                    <GitHubItems title="Actions" items={github.runs.map((item) => ({ ...item, label: item.displayTitle, state: item.conclusion || item.status }))} />
                  </div>
                )}
              </div>
            </section>
          )}

          {showCatalogs && <OpenVsxCatalog />}

          {showUpdates && (
            <section className="cc-panel" aria-labelledby="vdo-updates-heading">
              <div className="cc-panel-head">
                <div>
                  <h2 id="vdo-updates-heading" className="cc-panel-title">Desktop Updates</h2>
                  <span className="cc-panel-sub">Verify signed AppImage releases and manage automatic updates.</span>
                </div>
                <button type="button" className="cc-btn cc-btn-sm" onClick={() => void checkUpdates()}>
                  Check for updates
                </button>
              </div>
              <div className="cc-panel-body cc-stack-sm">
                {updates?.autoInstallSupported && (
                  <label className="cc-row-meta" style={{ display: 'inline-flex', alignItems: 'center', gap: 8, cursor: 'pointer' }}>
                    <input
                      type="checkbox"
                      checked={autoUpdate}
                      onChange={(event) => {
                        try {
                          window.localStorage.setItem(WORKSPACE_AUTO_UPDATE_KEY, String(event.target.checked));
                          setAutoUpdate(event.target.checked);
                        } catch { setUpdateMessage('Could not save your update preference.'); }
                      }}
                    />
                    Install verified updates automatically
                  </label>
                )}
                <p className="cc-row-meta" role="status">
                  {updateMessage || 'Check GitHub Releases for newer Kepler builds.'}
                </p>
                {updates?.update && (
                  <div className="vdo-workspace-actions">
                    <a href={updates.update.url} target="_blank" rel="noreferrer" className="cc-btn cc-btn-sm">
                      Download Kepler {updates.update.version}
                    </a>
                    {updates.autoInstallSupported && updates.update.verifiedInstallationAvailable && window.kepler?.installWorkspaceUpdate && (
                      <button
                        type="button"
                        className="cc-btn cc-btn-primary cc-btn-sm"
                        disabled={installingUpdate}
                        onClick={() => {
                          const targetVersion = updates.update?.version;
                          if (!targetVersion) return;
                          setPendingConfirm({
                            title: 'Verify & Install Update',
                            description: `Verify cryptographic signature and install Kepler ${targetVersion} into the per-user AppImage launcher?`,
                            confirmLabel: 'Install Update',
                            action: () => installUpdate(targetVersion),
                          });
                        }}
                      >
                        {installingUpdate ? 'Verifying update…' : 'Verify and install'}
                      </button>
                    )}
                  </div>
                )}
              </div>
            </section>
          )}

          {showGithubDocker && (
            <section className="cc-panel" aria-labelledby="vdo-docker-heading">
              <div className="cc-panel-head">
                <div>
                  <h2 id="vdo-docker-heading" className="cc-panel-title">Local Docker Daemon</h2>
                  <span className="cc-panel-sub">Inspect container status, stream logs, and start or stop local containers.</span>
                </div>
                <button type="button" className="cc-btn cc-btn-sm" disabled={dockerBusy} onClick={() => void useDocker(refreshContainers)}>
                  {containers ? 'Refresh containers' : 'Load containers'}
                </button>
              </div>
              <div className="cc-panel-body cc-stack-md">
                {dockerBusy && <p className="cc-row-meta">Waiting for Docker…</p>}
                {dockerError && <ErrorStateCard message={dockerError} onRetry={() => setDockerError('')} retryLabel="Dismiss" />}
                {!dockerError && containers?.length === 0 && <p className="cc-row-meta">No local containers found.</p>}
                {containers && containers.length > 0 && (
                  <ul className="vdo-workspace-items">
                    {containers.map((item) => (
                      <li key={item.ID}>
                        <div>
                          <strong>{item.Names}</strong>
                          <div className="cc-row-meta cc-mono">{item.Image} · {item.Status}</div>
                          {item.Ports && <div className="cc-row-meta cc-mono">{item.Ports}</div>}
                        </div>
                        <div className="vdo-workspace-actions">
                          <button
                            type="button"
                            className="cc-btn cc-btn-sm"
                            disabled={dockerBusy}
                            onClick={() => void useDocker(async () => {
                              setLogs({ name: item.Names, text: (await api.getDockerLogs(item.ID)).logs });
                            })}
                          >
                            Logs
                          </button>
                          {['running', 'exited', 'created'].includes(item.State) && (
                            <button
                              type="button"
                              className={`cc-btn cc-btn-sm ${item.State === 'running' ? 'cc-btn-danger' : 'cc-btn-primary'}`}
                              disabled={dockerBusy}
                              onClick={() => {
                                const action = item.State === 'running' ? 'stop' : 'start';
                                const execAction = () =>
                                  useDocker(async () => {
                                    await api.setDockerContainerState(item.ID, action);
                                    await refreshContainers();
                                  });
                                if (action === 'stop') {
                                  setPendingConfirm({
                                    title: 'Stop Docker Container',
                                    description: `Stop running container ${item.Names}? Active processes inside this container will terminate.`,
                                    confirmLabel: 'Stop Container',
                                    tone: 'danger',
                                    action: execAction,
                                  });
                                  return;
                                }
                                void execAction();
                              }}
                            >
                              {item.State === 'running' ? 'Stop' : 'Start'}
                            </button>
                          )}
                        </div>
                      </li>
                    ))}
                  </ul>
                )}
                {logs && (
                  <div className="kp-card-inset">
                    <div className="kp-market-section-title" style={{ marginBottom: 6 }}>Logs for {logs.name}</div>
                    <pre className="cc-diff-box" style={{ margin: 0 }}>{logs.text || 'No log entries.'}</pre>
                  </div>
                )}
              </div>
            </section>
          )}
        </>
      )}

      <ConfirmDialog
        open={Boolean(pendingConfirm)}
        title={pendingConfirm?.title ?? ''}
        description={pendingConfirm?.description ?? ''}
        confirmLabel={pendingConfirm?.confirmLabel ?? 'Confirm'}
        tone={pendingConfirm?.tone ?? 'primary'}
        busy={installingUpdate || dockerBusy}
        onCancel={() => setPendingConfirm(null)}
        onConfirm={async () => {
          const target = pendingConfirm;
          setPendingConfirm(null);
          if (target) await target.action();
        }}
      />
    </div>
  );
}
