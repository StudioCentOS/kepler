import type { BrowserReviewEvidence } from '../../../../shared/workspaceBrowser';
import { useEffect, useMemo, useState, type FormEvent, type ReactElement } from 'react';
import {
  Check,
  Copy,
  Download,
  FileCode2,
  FileText,
  ListChecks,
  MessageSquarePlus,
  Play,
  Send,
  ShieldCheck,
  Terminal,
} from 'lucide-react';
import type {
  ClosedLoopWorkflow,
  HerdrCliProfile,
  HerdrSession,
  OrchestrationPlan,
  OrchestrationStep,
} from '../../../../shared/commandCenter';
import {
  buildEvidenceLogLines,
  buildPlanArtifactSections,
  groupPlanStepsByLane,
  type ArtifactComment,
} from '../agentManagerHelpers';
import { buildArtifactVersions, downloadTextArtifact } from '../uiPrimitives';
import { StepStateBadge } from '../components/UiStates';
import type { ClientSessionTelemetry } from '../apiClient';

type ArtifactDocTab = 'plan' | 'tasks' | 'evidence';

interface Props {
  widthPx: number;
  busy: boolean;
  canManage: boolean;
  canApprove: boolean;
  activeWorkflow: ClosedLoopWorkflow | null;
  activePlan: OrchestrationPlan | null;
  activeSession: HerdrSession | null;
  herdrSessions: HerdrSession[];
  herdrCatalog: HerdrCliProfile[];
  verticalCliBindings: Record<string, string>;
  comments: ArtifactComment[];
  browserEvidenceRevision: number;
  reviewDestination: HerdrSession | null;
  streamTelemetry?: ClientSessionTelemetry | null;
  onAddComment: (targetKey: string, targetLabel: string, body: string) => Promise<boolean>;
  onSendCommentToAgent: (comment: ArtifactComment) => Promise<void>;
  onRunStepOnHerdr: (step: OrchestrationStep) => Promise<void>;
  onRouteActivePlan: () => Promise<void>;
  onAuthorizeWorkflow: (workflowId: string, decision: 'approve' | 'reject') => Promise<void>;
  onCollectEvidence: (session: HerdrSession) => Promise<void>;
}

export function AgentManagerInspector(props: Props): ReactElement {
  const {
    widthPx,
    busy,
    canManage,
    canApprove,
    activeWorkflow,
    activePlan,
    activeSession,
    herdrSessions,
    herdrCatalog,
    verticalCliBindings,
    comments,
  } = props;

  const [pickedTab, setArtifactTab] = useState<ArtifactDocTab>('plan');
  const [commentingKey, setCommentingKey] = useState<string | null>(null);
  const [commentDraft, setCommentDraft] = useState('');
  const [selectedVersion, setSelectedVersion] = useState<number>(1);
  const [copiedNotice, setCopiedNotice] = useState(false);

  const [screenshots, setScreenshots] = useState<BrowserReviewEvidence[]>([]);
  useEffect(() => {
    const browser = window.kepler?.workspaceBrowser;
    setScreenshots([]);
    if (!browser || !activeSession?.id) return;
    let active = true;
    void browser.listEvidence(activeSession.id).then((files) => { if (active) setScreenshots(files); }).catch(() => undefined);
    return () => { active = false; };
  }, [activeSession?.id, props.browserEvidenceRevision]);

  const cliById = useMemo(() => {
    const m = new Map<string, HerdrCliProfile>();
    for (const c of herdrCatalog) m.set(c.id, c);
    return m;
  }, [herdrCatalog]);

  const planSections = useMemo(
    () => buildPlanArtifactSections(activePlan, activeWorkflow, verticalCliBindings, cliById),
    [activePlan, activeWorkflow, verticalCliBindings, cliById],
  );

  const planLanes = useMemo(
    () => (activePlan ? groupPlanStepsByLane(activePlan.steps) : []),
    [activePlan],
  );

  const evidenceEntries = useMemo(() => buildEvidenceLogLines(herdrSessions), [herdrSessions]);

  // Only documents with something in them are offered: an empty plan or log is not a review.
  const docs: ArtifactDocTab[] = [
    ...(planSections.length > 0 ? (['plan'] as const) : []),
    ...(activePlan ? (['tasks'] as const) : []),
    ...(activeSession || screenshots.length > 0 || evidenceEntries.length > 0 ? (['evidence'] as const) : []),
  ];
  const artifactTab = docs.includes(pickedTab) ? pickedTab : (docs[0] ?? 'plan');

  const artifactMeta = useMemo(() => {
    if (artifactTab === 'plan') {
      const lines: string[] = [];
      for (const sec of planSections) {
        lines.push(`## ${sec.heading}`);
        for (const l of sec.lines) lines.push(l);
        const secComments = comments.filter((c) => c.targetKey === sec.key);
        for (const c of secComments) {
          lines.push(`> Review (${c.author}): ${c.body}`);
        }
        lines.push('');
      }
      const rawSnapshots = activePlan
        ? [
            {
              item: { kind: 'plan', title: 'implementation_plan.md' },
              createdAt: activePlan.updatedAt || activePlan.createdAt,
            },
          ]
        : [];
      const versions = buildArtifactVersions(rawSnapshots);
      return {
        title: 'implementation_plan.md',
        filename: 'implementation_plan.md',
        mime: 'text/markdown;charset=utf-8',
        content: lines.join('\n').trim() || 'No active plan yet.',
        versions,
      };
    }
    if (artifactTab === 'tasks') {
      const lines: string[] = [];
      for (const lane of planLanes) {
        lines.push(`## Lane ${lane.lane}`);
        for (const step of lane.steps) {
          const mark = step.status === 'completed' ? 'x' : ' ';
          lines.push(`- [${mark}] [${step.verticalId}] ${step.title} (${step.status})`);
        }
        lines.push('');
      }
      const versions = buildArtifactVersions(
        activePlan
          ? [{ item: { kind: 'tasks', title: 'task.md' }, createdAt: activePlan.updatedAt || activePlan.createdAt }]
          : [],
      );
      return {
        title: 'task.md',
        filename: 'task.md',
        mime: 'text/markdown;charset=utf-8',
        content: lines.join('\n').trim() || 'No tasks yet.',
        versions,
      };
    }
    {
      const parts: string[] = [];
      if (activeSession?.structuredEvidence) {
        parts.push(`# Evidence (${activeSession.paneId})`);
        parts.push(activeSession.structuredEvidence.summary || '');
        if (activeSession.structuredEvidence.git) {
          parts.push(`Base: ${activeSession.baseCommitSha || 'unknown'}`);
          if (activeSession.structuredEvidence.git.status) parts.push(activeSession.structuredEvidence.git.status);
          if (activeSession.structuredEvidence.git.trackedDiff) parts.push(activeSession.structuredEvidence.git.trackedDiff);
        }
      }
      if (screenshots.length > 0) {
        parts.push('# Browser Screenshots');
        for (const s of screenshots) {
          parts.push(`- ${s.phase || 'capture'} ${s.file} (${s.outcome || 'recorded'}) ${s.page || ''}`);
        }
      }
      for (const entry of evidenceEntries) {
        parts.push(`## ${entry.cliName} (${entry.paneId})`);
        parts.push(...entry.lines);
      }
      const versions = buildArtifactVersions(
        herdrSessions
          .filter((s) => s.structuredEvidence || s.terminalBuffer.length > 0)
          .map((s) => ({
            item: { kind: 'evidence', title: s.paneId },
            createdAt: s.updatedAt || s.createdAt,
          })),
      );
      return {
        title: activeSession?.structuredEvidence?.git?.trackedDiff ? 'evidence.diff' : 'evidence.log',
        filename: activeSession?.structuredEvidence?.git?.trackedDiff ? 'evidence.diff' : 'evidence.log',
        mime: 'text/plain;charset=utf-8',
        content: parts.join('\n').trim() || 'No evidence recorded yet.',
        versions,
      };
    }
  }, [artifactTab, planSections, comments, activePlan, planLanes, activeSession, screenshots, evidenceEntries, herdrSessions]);

  useEffect(() => {
    const latest = artifactMeta.versions.length > 0 ? artifactMeta.versions[artifactMeta.versions.length - 1].version : 1;
    setSelectedVersion(latest);
  }, [artifactTab, artifactMeta.versions.length]);

  const handleCopyArtifact = async (): Promise<void> => {
    try {
      await navigator.clipboard.writeText(artifactMeta.content);
      setCopiedNotice(true);
      window.setTimeout(() => setCopiedNotice(false), 1800);
    } catch {
      setCopiedNotice(false);
    }
  };

  const handleDownloadArtifact = (): void => {
    downloadTextArtifact(artifactMeta.filename, artifactMeta.content, artifactMeta.mime);
  };

  const handleSubmitComment = async (e: FormEvent, targetKey: string, targetLabel: string) => {
    e.preventDefault();
    const trimmed = commentDraft.trim();
    if (!trimmed) return;
    if (!await props.onAddComment(targetKey, targetLabel, trimmed)) return;
    setCommentDraft('');
    setCommentingKey(null);
  };

  if (docs.length === 0 && activeWorkflow?.currentStage !== 'awaiting_authorization') {
    return (
      <aside className="ag-right" aria-label="Review">
        <div className="ag-right-scroll">
          <p className="cc-panel-sub">Nothing to review yet. A plan and the changes its workers make show up here.</p>
        </div>
      </aside>
    );
  }

  return (
    <aside
      className="ag-right"
      style={{ width: widthPx ? '100%' : undefined }}
      aria-label="Review"
    >
      {/* Antigravity Split Artifact Document Sub-Tabs */}
      <div className="ag-artifact-bar">
          <div className="ag-artifact-tabs" role="tablist" aria-label="Artifact documents">
            {docs.includes('plan') && (
            <button
              type="button"
              role="tab"
              aria-selected={artifactTab === 'plan'}
              className={`ag-artifact-tab ${artifactTab === 'plan' ? 'active' : ''}`}
              onClick={() => setArtifactTab('plan')}
            >
              <FileCode2 size={12} />
              <span>implementation_plan.md</span>
            </button>
            )}
            {docs.includes('tasks') && (
            <button
              type="button"
              role="tab"
              aria-selected={artifactTab === 'tasks'}
              className={`ag-artifact-tab ${artifactTab === 'tasks' ? 'active' : ''}`}
              onClick={() => setArtifactTab('tasks')}
            >
              <ListChecks size={12} />
              <span>task.md</span>
            </button>
            )}
            {docs.includes('evidence') && (
            <button
              type="button"
              role="tab"
              aria-selected={artifactTab === 'evidence'}
              className={`ag-artifact-tab ${artifactTab === 'evidence' ? 'active' : ''}`}
              onClick={() => setArtifactTab('evidence')}
            >
              <Terminal size={12} />
              <span>evidence.log</span>
            </button>
            )}
          </div>

          {/* Unified Artifact Header Bar: Title, Version, Copy, Download */}
          <div className="kp-artifact-header">
            <div className="kp-artifact-title-wrap">
              {artifactTab === 'plan' && <FileCode2 size={13} style={{ color: 'var(--cc-accent)', flexShrink: 0 }} aria-hidden="true" />}
              {artifactTab === 'tasks' && <ListChecks size={13} style={{ color: 'var(--cc-accent)', flexShrink: 0 }} aria-hidden="true" />}
              {artifactTab === 'evidence' && <Terminal size={13} style={{ color: 'var(--cc-accent)', flexShrink: 0 }} aria-hidden="true" />}
              <strong className="kp-artifact-title cc-mono">{artifactMeta.title}</strong>
              {artifactMeta.versions.length > 1 ? (
                <select
                  aria-label="Artifact version"
                  className="kp-artifact-version-select cc-mono"
                  value={selectedVersion}
                  onChange={(e) => setSelectedVersion(Number(e.target.value))}
                >
                  {artifactMeta.versions.map((v) => (
                    <option key={`${v.item.kind}-${v.version}`} value={v.version}>
                      v{v.version} of {v.total}
                    </option>
                  ))}
                </select>
              ) : (
                <span className="kp-artifact-version cc-mono">
                  v{Math.max(1, selectedVersion)} of {Math.max(1, artifactMeta.versions.length)}
                </span>
              )}
            </div>
            <div className="kp-artifact-tools">
              <span className="kp-sr-only" role="status" aria-live="polite">
                {copiedNotice ? 'Copied artifact to clipboard' : ''}
              </span>
              <button
                type="button"
                className="kp-artifact-tool-btn"
                onClick={() => void handleCopyArtifact()}
                aria-label={`Copy ${artifactMeta.title}`}
                title={copiedNotice ? 'Copied' : `Copy ${artifactMeta.title}`}
              >
                {copiedNotice ? <Check size={13} aria-hidden="true" /> : <Copy size={13} aria-hidden="true" />}
                <span>{copiedNotice ? 'Copied' : 'Copy'}</span>
              </button>
              <button
                type="button"
                className="kp-artifact-tool-btn"
                onClick={handleDownloadArtifact}
                aria-label={`Download ${artifactMeta.filename}`}
                title={`Download ${artifactMeta.filename}`}
              >
                <Download size={13} aria-hidden="true" />
                <span>Download</span>
              </button>
            </div>
          </div>

          {/* Sticky Proceed / Dispatch Action Strip */}
          {(activePlan || activeWorkflow?.currentStage === 'awaiting_authorization') && (
            <div className="ag-artifact-actions">
              {activeWorkflow?.currentStage === 'awaiting_authorization' && canApprove && (
                <>
                  <button
                    type="button"
                    className="cc-btn cc-btn-primary cc-btn-sm"
                    disabled={busy}
                    onClick={() => void props.onAuthorizeWorkflow(activeWorkflow.id, 'approve')}
                  >
                    <ShieldCheck size={12} />
                    Proceed
                  </button>
                  <button
                    type="button"
                    className="cc-btn cc-btn-sm"
                    disabled={busy}
                    onClick={() => void props.onAuthorizeWorkflow(activeWorkflow.id, 'reject')}
                  >
                    Reject
                  </button>
                </>
              )}
              {activePlan && canManage && (
                <button
                  type="button"
                  className="cc-btn cc-btn-primary cc-btn-sm"
                  disabled={busy}
                  onClick={() => void props.onRouteActivePlan()}
                >
                  <Play size={11} />
                  Dispatch CLIs
                </button>
              )}
            </div>
          )}
        </div>

      <div className="ag-right-scroll">
          <div key={`${artifactTab}-${selectedVersion}`} className="kp-artifact-content">
            {props.streamTelemetry && props.streamTelemetry.turnCount > 0 && (
              <details className="kp-telemetry-strip">
                <summary className="kp-telemetry-summary">
                  <span>Session Telemetry</span>
                  <span className="cc-mono cc-num">
                    {props.streamTelemetry.turnCount} turn{props.streamTelemetry.turnCount === 1 ? '' : 's'} ·{' '}
                    {(props.streamTelemetry.totalInputTokens + props.streamTelemetry.totalOutputTokens).toLocaleString()} tok · $
                    {props.streamTelemetry.estimatedCostUsd.toFixed(4)}
                  </span>
                </summary>
                <div className="kp-telemetry-grid cc-mono cc-num">
                  <div>
                    <span className="kp-telemetry-lbl">Tools</span>
                    <strong>{props.streamTelemetry.toolCallCount}</strong>
                  </div>
                  <div>
                    <span className="kp-telemetry-lbl">In / Out</span>
                    <strong>
                      {props.streamTelemetry.totalInputTokens.toLocaleString()} / {props.streamTelemetry.totalOutputTokens.toLocaleString()}
                    </strong>
                  </div>
                  <div>
                    <span className="kp-telemetry-lbl">Latency</span>
                    <strong>{(props.streamTelemetry.totalDurationMs / 1000).toFixed(1)}s</strong>
                  </div>
                  <div>
                    <span className="kp-telemetry-lbl">Providers</span>
                    <strong>{props.streamTelemetry.providers.join(', ') || 'gemini'}</strong>
                  </div>
                </div>
              </details>
            )}
            {/* SUB-TAB 1: implementation_plan.md DOCUMENT WITH INLINE COMMENTS */}
            {artifactTab === 'plan' && (
              <>
                {planSections.length === 0 ? (
                  <div className="ag-doc-sheet">
                    <div className="ag-doc-head">
                      <FileText size={14} style={{ color: 'var(--cc-accent)' }} />
                      <strong>implementation_plan.md</strong>
                    </div>
                    <p style={{ margin: 0, fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-2)', lineHeight: 1.55 }}>
                      Start a Planning mission or select a workflow from the sidebar to inspect the structured Central
                      Brain plan, review parallel vertical lanes, and post inline agent review comments.
                    </p>
                  </div>
                ) : (
                  <div className="ag-doc-sheet">
                    <div className="ag-doc-head">
                      <span style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                        <FileCode2 size={14} style={{ color: 'var(--cc-accent)' }} />
                        <strong>implementation_plan.md</strong>
                      </span>
                      <span className="cc-mono" style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-3)' }}>
                        {comments.length} comment{comments.length === 1 ? '' : 's'}
                      </span>
                    </div>

                    {planSections.map((sec) => {
                      const secComments = comments.filter((c) => c.targetKey === sec.key);
                      const formKey = `${activePlan?.id ?? ''}:${sec.key}`;
                      const isCommenting = commentingKey === formKey;
                      return (
                        <div key={sec.key} className="ag-doc-section">
                          <div className="ag-doc-sec-head">
                            <span className="ag-doc-sec-title">{sec.heading}</span>
                            <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                              {sec.badge && (
                                <span className="cc-mono" style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-3)' }}>
                                  {sec.badge}
                                </span>
                              )}
                              <button
                                type="button"
                                className="ag-comment-trigger"
                                aria-label={`Add review comment on ${sec.heading}`}
                                disabled={!activePlan || busy || (!canManage && !props.canApprove)}
                                onClick={() => {
                                  setCommentingKey(isCommenting ? null : formKey);
                                  setCommentDraft('');
                                }}
                              >
                                <MessageSquarePlus size={12} />
                                <span>Comment</span>
                              </button>
                            </div>
                          </div>

                          <div className="ag-doc-lines">
                            {sec.lines.map((line, i) => (
                              <div key={`${sec.key}-l-${i}`} className="ag-doc-line">
                                {line}
                              </div>
                            ))}
                          </div>

                          {/* Inline Review Comment Box */}
                          {isCommenting && (
                            <form
                              className="ag-comment-form"
                              onSubmit={(e) => void handleSubmitComment(e, sec.key, sec.heading)}
                            >
                              <textarea
                                autoFocus
                                rows={2}
                                name="body"
                                required
                                maxLength={3000}
                                disabled={busy}
                                aria-label={`Review feedback for ${sec.heading}`}
                                className="cc-textarea"
                                style={{ fontSize: 'var(--cc-fs-xs)' }}
                                placeholder="Leave targeted feedback (e.g. tighten RBAC check or switch V04 to OpenCode)..."
                                value={commentDraft}
                                onChange={(e) => setCommentDraft(e.target.value)}
                              />
                              <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
                                <button
                                  type="button"
                                  className="cc-btn cc-btn-sm"
                                  onClick={() => setCommentingKey(null)}
                                >
                                  Cancel
                                </button>
                                <button
                                  type="submit"
                                  className="cc-btn cc-btn-primary cc-btn-sm"
                                  disabled={busy}
                                >
                                  Add Comment
                                </button>
                              </div>
                            </form>
                          )}

                          {/* Existing Inline Review Comments */}
                          {secComments.length > 0 && (
                            <div className="ag-comment-thread">
                              {secComments.map((c) => (
                                <div key={c.id} className="ag-comment-card">
                                  <div className="ag-inspector-row" style={{ fontSize: 'var(--cc-fs-xs)' }}>
                                    <strong>{c.author}</strong>
                                    <span className={`ag-status ${c.delivery ? 'ok' : 'info'}`} style={{ fontSize: 'var(--cc-fs-xs)' }}>
                                      {c.delivery ? `Acknowledged by ${c.delivery.paneId}` : 'Saved feedback'}
                                    </span>
                                  </div>
                                  <div style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-2)', lineHeight: 1.45 }}>
                                    {c.body}
                                  </div>
                                  {!c.delivery && canManage && (
                                    <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
                                      <button
                                        type="button"
                                        className="cc-btn cc-btn-primary cc-btn-sm"
                                        disabled={busy || !props.reviewDestination}
                                        onClick={() => void props.onSendCommentToAgent(c)}
                                      >
                                        <Send size={11} />
                                        {props.reviewDestination ? `Send to ${props.reviewDestination.paneId}` : 'Select a session for this plan'}
                                      </button>
                                    </div>
                                  )}
                                </div>
                              ))}
                            </div>
                          )}
                        </div>
                      );
                    })}
                  </div>
                )}
              </>
            )}

            {/* SUB-TAB 2: task.md INTERACTIVE PARALLEL LANE CHECKLIST */}
            {artifactTab === 'tasks' && (
              <>
                {!activePlan ? (
                  <div className="ag-doc-sheet">
                    <div className="ag-doc-head">
                      <ListChecks size={14} style={{ color: 'var(--cc-accent)' }} />
                      <strong>task.md</strong>
                    </div>
                    <p style={{ margin: 0, fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-2)' }}>
                      No active orchestration plan selected. Launch a Planning mission to generate a parallel DAG task
                      checklist with 1-click Herdr CLI execution per step.
                    </p>
                  </div>
                ) : (
                  <div className="ag-doc-sheet">
                    <div className="ag-doc-head">
                      <span style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                        <ListChecks size={14} style={{ color: 'var(--cc-accent)' }} />
                        <strong>task.md ({activePlan.steps.length} steps)</strong>
                      </span>
                      <span className="cc-mono" style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-3)' }}>
                        {planLanes.length} DAG lane{planLanes.length === 1 ? '' : 's'}
                      </span>
                    </div>

                    {planLanes.map((lane) => (
                      <div key={lane.lane} className="ag-doc-section">
                        <div className="ag-doc-sec-head">
                          <span className="ag-doc-sec-title">Lane {lane.lane}</span>
                          <span className="cc-mono" style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-3)' }}>
                            {lane.steps.length} parallel step{lane.steps.length === 1 ? '' : 's'}
                          </span>
                        </div>
                        <div className="ag-kv-list">
                          {lane.steps.map((step) => {
                            const cliId = verticalCliBindings[step.verticalId] || 'claude-code';
                            const cliName = cliById.get(cliId)?.name || cliId;
                            return (
                              <div key={step.id} className="ag-task-step-row">
                                <div style={{ minWidth: 0, flex: 1 }}>
                                  <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                                    <span className="cc-mono" style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-accent)' }}>
                                      {step.verticalId}
                                    </span>
                                    <StepStateBadge status={step.status} />
                                  </div>
                                  <div style={{ fontSize: 'var(--cc-fs-xs)', fontWeight: 500, color: 'var(--cc-text)', marginTop: 2 }}>
                                    {step.title}
                                  </div>
                                  <div className="cc-row-meta cc-mono" style={{ marginTop: 1, fontSize: 'var(--cc-fs-xs)' }}>
                                    {cliName} · risk={step.riskLevel || 'low'}
                                  </div>
                                </div>
                                {canManage && (
                                  <button
                                    type="button"
                                    className="cc-btn cc-btn-sm"
                                    disabled={busy}
                                    title={`Spawn ${cliName} for ${step.verticalId}`}
                                    onClick={() => void props.onRunStepOnHerdr(step)}
                                  >
                                    <Play size={10} />
                                    Run
                                  </button>
                                )}
                              </div>
                            );
                          })}
                        </div>
                      </div>
                    ))}
                  </div>
                )}
              </>
            )}

            {/* SUB-TAB 3: herdr_evidence.log */}
            {artifactTab === 'evidence' && (
              <>
                {activeSession && (
                  <button
                    type="button"
                    className="cc-btn cc-btn-primary cc-btn-sm"
                    style={{ justifyContent: 'center' }}
                    disabled={busy}
                    onClick={() => void props.onCollectEvidence(activeSession)}
                  >
                    <Terminal size={12} />
                    Collect Structured Evidence ({activeSession.paneId})
                  </button>
                )}

                {activeSession && screenshots.length > 0 && (
                  <section className="ag-inspector-block" aria-label="Browser evidence">
                    <strong>Browser evidence</strong>
                    {screenshots.map(({ file, capturedAt, page, phase, outcome, baseCommitSha }) => (
                      <button key={file} type="button" className="ag-ghost-btn"
                        onClick={() => void window.kepler?.workspaceBrowser?.revealEvidence(activeSession.id, file)}>
                        {phase === 'before' ? 'Before · ' : phase === 'after' ? 'After · ' : ''}
                        {new Date(capturedAt).toLocaleString()} · PNG
                        {outcome && <span>{outcome === 'pass' ? 'Passed' : 'Failed'}</span>}
                        {page && <span>{page}</span>}
                        {baseCommitSha && <span title={baseCommitSha}>Base {baseCommitSha.slice(0, 12)}</span>}
                      </button>
                    ))}
                  </section>
                )}

                {activeSession?.structuredEvidence && (
                  <div className="ag-inspector-block">
                    <div className="ag-inspector-row">
                      <strong style={{ fontSize: 'var(--cc-fs-xs)' }}>Latest Collected Evidence</strong>
                      <span className="ag-status muted">collected</span>
                    </div>
                    <div style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-2)' }}>
                      {activeSession.structuredEvidence.summary}
                    </div>
                    {activeSession.structuredEvidence.git && (
                      <details className="ag-mission-evidence">
                        <summary>Observed Git state</summary>
                        <code>Base {activeSession.baseCommitSha?.slice(0, 12)}</code>
                        <p>git diff --check · {activeSession.structuredEvidence.git.diffCheckExitCode ?? 'unavailable'}</p>
                        <pre>{[activeSession.structuredEvidence.git.status, activeSession.structuredEvidence.git.trackedDiff]
                          .filter(Boolean).join('\n') || 'No changes in the worktree'}</pre>
                      </details>
                    )}
                    {activeSession.structuredEvidence.attachedToPlanId && (
                      <div className="cc-row-meta" style={{ marginTop: 0 }}>
                        Plan <code className="cc-mono">{activeSession.structuredEvidence.attachedToPlanId}</code>
                      </div>
                    )}
                  </div>
                )}

                {evidenceEntries.length === 0 ? (
                  <div className="ag-doc-sheet">
                    <p style={{ margin: 0, fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-2)' }}>
                      No Herdr CLI sessions recorded yet. Spawn a CLI agent or dispatch a plan to inspect redacted PTY
                      evidence logs here.
                    </p>
                  </div>
                ) : (
                  evidenceEntries.map((entry) => (
                    <div key={entry.paneId} className="ag-inspector-block">
                      <div className="ag-inspector-row">
                        <strong className="cc-mono" style={{ fontSize: 'var(--cc-fs-xs)' }}>
                          {entry.cliName} · {entry.paneId}
                        </strong>
                      </div>
                      <div style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-2)' }}>{entry.summary}</div>
                      <div className="ag-evidence-code">
                        {entry.lines.map((ln, idx) => (
                          <div key={idx}>{ln}</div>
                        ))}
                      </div>
                    </div>
                  ))
                )}
              </>
            )}

          </div>
      </div>
    </aside>
  );
}
