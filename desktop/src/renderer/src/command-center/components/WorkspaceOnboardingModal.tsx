import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { useModalFocus } from '../modalFocus';
import { FolderPicker } from './FolderPicker';
import {
  Bell,
  Check,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  Copy,
  FolderGit2,
  FolderPlus,
  GitBranch,
  Terminal,
  X,
} from 'lucide-react';
import type { HerdrCliProfile, Project, Repository } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { AttentionGlyph } from './AttentionBadge';
import {
  DEFAULT_CLI_STORAGE_KEY,
  ONBOARDING_STEPS,
  defaultFirstTaskTitle,
  notificationPermissionState,
  onboardingChecks,
  resolveDefaultCli,
  type NotificationPermissionState,
  type OnboardingStepId,
} from '../onboarding';

export interface WorkspaceOnboardingModalProps {
  open: boolean;
  projects: Project[];
  repositories: Repository[];
  focusedProjectId: string | null;
  herdrCatalog: HerdrCliProfile[];
  onClose: () => void;
  onWorkspaceReady: (projectId: string) => Promise<void>;
  onToast: (msg: string) => void;
}

const HERDR_INSTALL_COMMANDS: Record<string, string> = {
  claude: 'npm i -g @anthropic-ai/claude-code',
  codex: 'npm i -g @openai/codex',
  opencode: 'npm i -g opencode-ai',
  gemini: 'npm i -g @google/gemini-cli',
  'cursor-agent': 'curl https://cursor.com/install -fsS | bash',
  amp: 'npm i -g @sourcegraph/amp',
  gh: 'gh extension install github/gh-copilot',
  kimi: 'uv tool install --python 3.13 kimi-cli',
  qwen: 'npm i -g @qwen-code/qwen-code',
  hermes: 'pipx install hermes-agent',
  grok: 'npm i -g @vibe-kit/grok-cli',
  droid: 'curl -fsSL https://app.factory.ai/cli | sh',
  kilocode: 'npm i -g @kilocode/cli',
};

const STEP_INDEX: Record<OnboardingStepId, number> = { cli: 0, repo: 1, notifications: 2, task: 3 };

function savedCli(): string | null {
  try {
    return localStorage.getItem(DEFAULT_CLI_STORAGE_KEY);
  } catch {
    return null;
  }
}

export function WorkspaceOnboardingModal({
  open,
  projects,
  repositories,
  focusedProjectId,
  herdrCatalog,
  onClose,
  onWorkspaceReady,
  onToast,
}: WorkspaceOnboardingModalProps): ReactElement | null {
  const [step, setStep] = useState(0);
  const [repoMode, setRepoMode] = useState<'attach' | 'create'>('attach');
  const [selectedProjectId, setSelectedProjectId] = useState(focusedProjectId || projects[0]?.id || '');
  const [localPath, setLocalPath] = useState('');
  const [newName, setNewName] = useState('');
  const [newDesc, setNewDesc] = useState('');
  const [busy, setBusy] = useState(false);
  const [copiedCli, setCopiedCli] = useState<string | null>(null);
  const [defaultCliId, setDefaultCliId] = useState(() => resolveDefaultCli(herdrCatalog, savedCli()));
  const [notifyPermission, setNotifyPermission] = useState<NotificationPermissionState>('unsupported');
  const [taskTitle, setTaskTitle] = useState(() => defaultFirstTaskTitle(repositories.find((repo) => repo.localPath)?.fullName));
  const [taskRepositoryId, setTaskRepositoryId] = useState('');
  const [formError, setFormError] = useState('');
  const dialogRef = useModalFocus<HTMLDivElement>(open);

  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent): void => {
      if (event.key === 'Escape' && !busy) onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, busy, onClose]);

  useEffect(() => {
    if (!open) return;
    setStep(0);
    setSelectedProjectId(focusedProjectId || projects[0]?.id || '');
    setDefaultCliId(resolveDefaultCli(herdrCatalog, savedCli()));
    setNotifyPermission(notificationPermissionState());
    setFormError('');
    // Reopen starts from the first step with current defaults.
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (!defaultCliId || herdrCatalog.some((cli) => cli.id === defaultCliId)) return;
    setDefaultCliId(resolveDefaultCli(herdrCatalog, savedCli()));
  }, [herdrCatalog, defaultCliId]);

  if (!open) return null;

  const activeProjectId = selectedProjectId || projects[0]?.id || '';
  const attachedRepos = repositories.filter((repo) => repo.localPath);
  const projectRepos = repositories.filter((repo) => repo.projectId === activeProjectId);
  const activeRepo = projectRepos.find((repo) => repo.id === taskRepositoryId) ?? projectRepos.find((repo) => repo.localPath) ?? projectRepos[0];
  const installedCount = herdrCatalog.filter((cli) => cli.binaryInstalledLocally).length;
  const checks = onboardingChecks({
    catalog: herdrCatalog,
    repositories,
    projects,
    notificationPermission: notifyPermission,
  });

  async function ensureTargetProject(): Promise<string> {
    if (activeProjectId) return activeProjectId;
    const created = await api.createProject({ name: 'Main Workspace', environment: 'staging' });
    setSelectedProjectId(created.project.id);
    return created.project.id;
  }

  async function handleAttachLocal(e: FormEvent): Promise<void> {
    e.preventDefault();
    setBusy(true);
    setFormError('');
    try {
      const pid = await ensureTargetProject();
      const res = await api.attachCurrentWorkspace(pid, localPath);
      await onWorkspaceReady(pid);
      onToast(`Attached local repository "${res.repository.fullName}"`);
      setStep(STEP_INDEX.notifications);
    } catch (err) {
      const message = err instanceof Error ? err.message : 'Failed to attach local directory';
      setFormError(message);
      onToast(message);
    } finally {
      setBusy(false);
    }
  }

  async function handleCreateProject(e: FormEvent): Promise<void> {
    e.preventDefault();
    const trimmed = newName.trim();
    if (trimmed.length < 2) return;
    setBusy(true);
    setFormError('');
    try {
      const res = await api.createProject({
        name: trimmed,
        description: newDesc.trim() || undefined,
        environment: 'staging',
      });
      setNewName('');
      setNewDesc('');
      setSelectedProjectId(res.project.id);
      await onWorkspaceReady(res.project.id);
      onToast(`Created workspace "${res.project.name}"`);
      setRepoMode('attach');
    } catch (err) {
      const message = err instanceof Error ? err.message : 'Failed to create workspace';
      setFormError(message);
      onToast(message);
    } finally {
      setBusy(false);
    }
  }

  async function requestNotifications(): Promise<void> {
    if (typeof Notification === 'undefined') return;
    try {
      const result = await Notification.requestPermission();
      setNotifyPermission(result);
      onToast(result === 'granted' ? 'Desktop notifications enabled' : 'Desktop notifications were not enabled');
    } catch {
      setNotifyPermission(notificationPermissionState());
    }
  }

  async function handleCreateFirstTask(e: FormEvent): Promise<void> {
    e.preventDefault();
    const title = taskTitle.trim();
    if (title.length < 2 || !activeProjectId || busy) return;
    setBusy(true);
    setFormError('');
    try {
      await api.createTask({
        title,
        projectId: activeProjectId,
        repositoryId: activeRepo?.id,
        status: 'todo',
        priority: 'medium',
      });
      await onWorkspaceReady(activeProjectId);
      onToast(`Created first task "${title.slice(0, 48)}"`);
      onClose();
    } catch (err) {
      const message = err instanceof Error ? err.message : 'Failed to create task';
      setFormError(message);
      onToast(message);
    } finally {
      setBusy(false);
    }
  }

  function chooseDefaultCli(id: string): void {
    setDefaultCliId(id);
    try {
      localStorage.setItem(DEFAULT_CLI_STORAGE_KEY, id);
    } catch {
      // Private mode still lets the choice apply for this session.
    }
  }

  function footer(children: ReactElement | ReactElement[]): ReactElement {
    return <footer className="kp-modal-foot">{children}</footer>;
  }

  return (
    <div
      ref={dialogRef}
      className="kp-modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="Workspace setup and CLI readiness"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && !busy) onClose();
      }}
    >
      <div className="kp-modal-panel kp-modal-wide kp-onboard-panel">
        <header className="kp-modal-head">
          <div>
            <h2 className="kp-modal-title">Workspace setup</h2>
            <p className="kp-modal-sub">Four short steps: default CLI, repository, notifications, and a first task.</p>
          </div>
          <button type="button" className="ag-icon-btn" aria-label="Close workspace setup" onClick={onClose} disabled={busy}>
            <X size={16} />
          </button>
        </header>

        <nav className="kp-onboard-steps" aria-label="Setup steps">
          <ol>
            {ONBOARDING_STEPS.map((item, index) => (
              <li key={item.id}>
                <button
                  type="button"
                  className={`kp-onboard-step ${step === index ? 'active' : ''}`}
                  aria-current={step === index ? 'step' : undefined}
                  onClick={() => !busy && setStep(index)}
                >
                  <span className="kp-onboard-step-num cc-num">{index + 1}</span>
                  <span>
                    <strong>{item.label}</strong>
                    <small>{item.hint}</small>
                  </span>
                </button>
              </li>
            ))}
          </ol>
        </nav>

        <div className="kp-onboard-checks" aria-label="Preflight checks">
          {checks.map((check) => (
            <button
              key={check.step}
              type="button"
              className={`kp-onboard-check${check.ok ? ' is-ok' : check.blocking ? ' is-blocking' : ' is-warning'}`}
              onClick={() => !busy && setStep(STEP_INDEX[check.step])}
            >
              <AttentionGlyph state={check.ok ? 'done' : check.blocking ? 'needs_you' : 'waiting'} />
              <span>{check.message}</span>
            </button>
          ))}
        </div>

        {formError && <p className="kp-task-feedback is-bad" role="alert" style={{ margin: '0 20px 8px' }}>{formError}</p>}

        {step === 0 && (
          <div className="kp-modal-form">
            <p className="kp-empty-note" style={{ margin: 0 }}>
              Kepler orchestrates coding CLIs through Herdr. Pick the one new missions start with; green means it is detected in this host PATH.
            </p>
            <label className="kp-field">
              <span>Default coding CLI</span>
              <select
                className="cc-select"
                aria-label="Default coding CLI"
                value={defaultCliId}
                onChange={(e) => chooseDefaultCli(e.target.value)}
              >
                {herdrCatalog.length === 0 && <option value="claude-code">Claude Code (default)</option>}
                {herdrCatalog.map((cli) => (
                  <option key={cli.id} value={cli.id}>
                    {cli.name}{cli.binaryInstalledLocally ? '' : ' (not installed)'}
                  </option>
                ))}
              </select>
            </label>
            <div className="kp-onboard-cli-grid">
              {herdrCatalog.map((cli) => {
                const installHint = HERDR_INSTALL_COMMANDS[cli.binary] || `npm i -g ${cli.binary}`;
                return (
                  <div key={cli.id} className={`kp-onboard-cli-row${defaultCliId === cli.id ? ' is-default' : ''}`}>
                    <div className="kp-ag-row-left" style={{ minWidth: 0, flexDirection: 'column', alignItems: 'flex-start', gap: 2 }}>
                      <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
                        <AttentionGlyph state={cli.binaryInstalledLocally ? 'done' : 'waiting'} />
                        <strong className="kp-ag-truncate" style={{ fontSize: 'var(--cc-fs-sm)' }}>{cli.name}</strong>
                        <span className="cc-mono" style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-3)' }}>{cli.binary}</span>
                        {defaultCliId === cli.id && <span className="kp-onboard-default-tag">Default</span>}
                      </div>
                      {!cli.binaryInstalledLocally && (
                        <code className="kp-onboard-cli-cmd cc-mono">{installHint}</code>
                      )}
                    </div>
                    {cli.binaryInstalledLocally ? (
                      <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4, fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-ok)', flexShrink: 0 }}>
                        <CheckCircle2 size={12} /> Ready
                      </span>
                    ) : (
                      <button
                        type="button"
                        className="kp-ag-mini-btn"
                        title={`Copy install command: ${installHint}`}
                        aria-label={`Copy install command for ${cli.name}`}
                        onClick={() => {
                          void navigator.clipboard?.writeText(installHint);
                          setCopiedCli(cli.id);
                          setTimeout(() => setCopiedCli(null), 1600);
                        }}
                      >
                        {copiedCli === cli.id ? <Check size={10} /> : <Copy size={10} />}
                      </button>
                    )}
                  </div>
                );
              })}
            </div>
            <p className="cc-row-meta" style={{ margin: 0 }}>
              {installedCount > 0
                ? `${installedCount} of ${herdrCatalog.length} CLIs are ready on this computer.`
                : herdrCatalog.length === 0
                  ? 'No CLI catalog was read; the default CLI will be used.'
                  : 'No CLI is installed yet. You can still continue and copy an install command later.'}
            </p>
            {footer(
              <>
                <button type="button" className="cc-btn" onClick={onClose}>Cancel</button>
                <button type="button" className="kp-gold-cta" onClick={() => setStep(1)}>
                  <span>Next: repository</span>
                  <ChevronRight size={13} aria-hidden="true" />
                </button>
              </>,
            )}
          </div>
        )}

        {step === 1 && (
          <div className="kp-modal-form">
            <div className="kp-onboard-subtabs" role="group" aria-label="Repository source">
              <button
                type="button"
                className={`kp-onboard-subtab${repoMode === 'attach' ? ' active' : ''}`}
                aria-pressed={repoMode === 'attach'}
                onClick={() => setRepoMode('attach')}
              >
                <FolderGit2 size={13} aria-hidden="true" /> Attach local
              </button>
              <button
                type="button"
                className={`kp-onboard-subtab${repoMode === 'create' ? ' active' : ''}`}
                aria-pressed={repoMode === 'create'}
                onClick={() => setRepoMode('create')}
              >
                <FolderPlus size={13} aria-hidden="true" /> New workspace
              </button>
            </div>

            {repoMode === 'attach' && (
              <form className="kp-onboard-form" onSubmit={(e) => void handleAttachLocal(e)}>
                {projects.length > 0 && (
                  <label className="kp-field">
                    <span>Target workspace</span>
                    <select
                      className="cc-select"
                      aria-label="Target workspace"
                      value={activeProjectId}
                      onChange={(e) => setSelectedProjectId(e.target.value)}
                    >
                      {projects.map((p) => (
                        <option key={p.id} value={p.id}>
                          {p.name} ({p.key})
                        </option>
                      ))}
                    </select>
                  </label>
                )}
                <div className="kp-field">
                  <span>Folder on this computer</span>
                  <FolderPicker value={localPath} onChange={setLocalPath} />
                </div>
                {attachedRepos.length > 0 && (
                  <div className="kp-studio-roster">
                    <div className="kp-studio-roster-head">
                      <span>Attached local checkouts ({attachedRepos.length})</span>
                    </div>
                    <div className="kp-ag-flat-list">
                      {attachedRepos.slice(0, 4).map((r) => (
                        <div key={r.id} className="kp-ag-kv-row">
                          <span className="cc-mono" style={{ color: 'var(--cc-text)' }}>
                            <GitBranch size={11} style={{ verticalAlign: 'middle', marginRight: 4 }} />
                            {r.fullName}
                          </span>
                          <span className="cc-mono kp-ag-truncate" style={{ maxWidth: 260, color: 'var(--cc-text-3)' }}>
                            {r.localPath}
                          </span>
                        </div>
                      ))}
                    </div>
                  </div>
                )}
                <button type="submit" className="kp-gold-cta kp-onboard-inline-submit" disabled={busy || !localPath}>
                  <FolderGit2 size={13} aria-hidden="true" />
                  <span>{busy ? 'Attaching…' : 'Attach folder'}</span>
                </button>
              </form>
            )}

            {repoMode === 'create' && (
              <form className="kp-onboard-form" onSubmit={(e) => void handleCreateProject(e)}>
                <label className="kp-field">
                  <span>Workspace name</span>
                  <input
                    className="cc-input"
                    required
                    minLength={2}
                    maxLength={80}
                    placeholder="e.g. Payments Core or Web App"
                    value={newName}
                    onChange={(e) => setNewName(e.target.value)}
                    autoFocus
                  />
                </label>
                <label className="kp-field">
                  <span>Description (optional)</span>
                  <textarea
                    className="cc-textarea"
                    rows={2}
                    placeholder="Short scope or architecture note shared with Central Brain…"
                    value={newDesc}
                    onChange={(e) => setNewDesc(e.target.value)}
                  />
                </label>
                <button type="submit" className="kp-gold-cta kp-onboard-inline-submit" disabled={busy || newName.trim().length < 2}>
                  <FolderPlus size={13} aria-hidden="true" />
                  <span>{busy ? 'Creating…' : 'Create workspace'}</span>
                </button>
              </form>
            )}

            {footer(
              <>
                <button type="button" className="cc-btn" onClick={() => setStep(0)} disabled={busy}>
                  <ChevronLeft size={13} aria-hidden="true" /> Back
                </button>
                <button type="button" className="cc-btn" onClick={onClose} disabled={busy}>Cancel</button>
                <button type="button" className="kp-gold-cta" onClick={() => setStep(2)} disabled={busy}>
                  <span>Next: notifications</span>
                  <ChevronRight size={13} aria-hidden="true" />
                </button>
              </>,
            )}
          </div>
        )}

        {step === 2 && (
          <div className="kp-modal-form">
            <div className="kp-onboard-notify-card">
              <span className="kp-onboard-notify-icon" aria-hidden="true">
                <Bell size={18} />
              </span>
              <div>
                <strong>When an agent needs you</strong>
                <p>
                  Needs-you approvals, blocked tasks and waiting sessions always appear in the Inbox.
                  Desktop notifications additionally alert you while Kepler is open.
                </p>
                <p className="cc-row-meta" style={{ margin: 0 }}>
                  Current desktop permission:{' '}
                  {notifyPermission === 'granted'
                    ? 'granted'
                    : notifyPermission === 'denied'
                      ? 'denied'
                      : notifyPermission === 'unsupported'
                        ? 'not available in this window'
                        : 'not requested yet'}
                </p>
              </div>
            </div>
            <div className="kp-onboard-notify-actions">
              <button
                type="button"
                className="cc-btn cc-btn-primary cc-btn-sm"
                disabled={notifyPermission === 'granted' || notifyPermission === 'denied' || notifyPermission === 'unsupported'}
                onClick={() => void requestNotifications()}
              >
                <Bell size={13} aria-hidden="true" />
                <span>{notifyPermission === 'granted' ? 'Desktop notifications enabled' : 'Enable desktop notifications'}</span>
              </button>
              {notifyPermission === 'granted' && (
                <span className="kp-onboard-permission-ok"><CheckCircle2 size={13} aria-hidden="true" /> Ready</span>
              )}
            </div>
            {footer(
              <>
                <button type="button" className="cc-btn" onClick={() => setStep(1)}>
                  <ChevronLeft size={13} aria-hidden="true" /> Back
                </button>
                <button type="button" className="cc-btn" onClick={onClose}>Skip</button>
                <button type="button" className="kp-gold-cta" onClick={() => setStep(3)}>
                  <span>Next: first task</span>
                  <ChevronRight size={13} aria-hidden="true" />
                </button>
              </>,
            )}
          </div>
        )}

        {step === 3 && (
          <form className="kp-modal-form" onSubmit={(e) => void handleCreateFirstTask(e)}>
            {projects.length === 0 ? (
              <p className="kp-empty-note" role="status">
                Add or create a workspace first, then come back to give it a first task.
              </p>
            ) : (
              <>
                <label className="kp-field">
                  <span>Workspace</span>
                  <select
                    className="cc-select"
                    aria-label="Task workspace"
                    value={activeProjectId}
                    onChange={(e) => setSelectedProjectId(e.target.value)}
                  >
                    {projects.map((p) => (
                      <option key={p.id} value={p.id}>{p.name} ({p.key})</option>
                    ))}
                  </select>
                </label>
                {projectRepos.length > 0 && (
                  <label className="kp-field">
                    <span>Repository</span>
                    <select
                      className="cc-select"
                      aria-label="Task repository"
                      value={activeRepo?.id ?? ''}
                      onChange={(e) => setTaskRepositoryId(e.target.value)}
                    >
                      <option value="">No repository</option>
                      {projectRepos.map((repo) => (
                        <option key={repo.id} value={repo.id}>{repo.fullName}</option>
                      ))}
                    </select>
                  </label>
                )}
                <label className="kp-field">
                  <span>First task title</span>
                  <input
                    className="cc-input"
                    aria-label="First task title"
                    required
                    minLength={2}
                    maxLength={200}
                    value={taskTitle}
                    onChange={(e) => setTaskTitle(e.target.value)}
                  />
                </label>
                <p className="cc-row-meta" style={{ margin: 0 }}>
                  It lands in To do so you can open it, start a workspace, or assign it on the task board.
                </p>
              </>
            )}
            {footer(
              <>
                <button type="button" className="cc-btn" onClick={() => setStep(2)} disabled={busy}>
                  <ChevronLeft size={13} aria-hidden="true" /> Back
                </button>
                <button type="button" className="cc-btn" onClick={onClose} disabled={busy}>Skip</button>
                <button
                  type="submit"
                  className="kp-gold-cta"
                  disabled={busy || projects.length === 0 || taskTitle.trim().length < 2}
                >
                  <Terminal size={13} aria-hidden="true" />
                  <span>{busy ? 'Creating…' : 'Create first task'}</span>
                </button>
              </>,
            )}
          </form>
        )}
      </div>
    </div>
  );
}
