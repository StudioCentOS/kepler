import { useCallback, useEffect, useRef, useState, type FormEvent, type ReactElement, type ReactNode } from 'react';
import { Activity, AlertTriangle, CheckCircle2, FlaskConical, Plus } from 'lucide-react';
import type {
  CapabilityActivationSnapshot,
  ModelComparisonReport,
  ModelRole,
  ModelRoute,
  PortfolioReadinessReport,
  PortfolioSignal,
} from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { humanStatus, toneForStatus } from '../agentManagerHelpers';

type Overview = Awaited<ReturnType<typeof api.getAutonomousOverview>>;

/** One read of the overview, refreshed after every write. */
function useOverview(onToast: (message: string) => void): { overview: Overview | null; reload: () => Promise<void> } {
  const [overview, setOverview] = useState<Overview | null>(null);
  // The toast function is new on every render of its owner; the load must not restart with it.
  const toast = useRef(onToast);
  toast.current = onToast;
  const reload = useCallback(async () => {
    try {
      setOverview(await api.getAutonomousOverview());
    } catch (err) {
      toast.current(err instanceof Error ? err.message : 'Could not load the runtime overview');
    }
  }, []);
  useEffect(() => {
    void reload();
  }, [reload]);
  return { overview, reload };
}

/** A closed section whose content loads only once it is opened. */
export function Advanced({ title, children }: { title: string; children: ReactNode }): ReactElement {
  const [open, setOpen] = useState(false);
  return (
    <details className="kp-advanced" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>{title}</summary>
      {open && children}
    </details>
  );
}

/** Remote endpoints, the live health probe and role comparisons: setup work, so it lives in Settings. */
export function ModelTools({ canGovern, onToast }: { canGovern: boolean; onToast: (message: string) => void }): ReactElement {
  const { overview, reload } = useOverview(onToast);
  const [busy, setBusy] = useState(false);
  const [credRouteId, setCredRouteId] = useState('');
  const [credEndpoint, setCredEndpoint] = useState('');
  const [credApiKey, setCredApiKey] = useState('');
  const [otlpEndpointInput, setOtlpEndpointInput] = useState('');
  const [otlpHeaderInput, setOtlpHeaderInput] = useState('');
  const [compareRole, setCompareRole] = useState<ModelRole>('chief_intelligence');
  const [showAddCandidate, setShowAddCandidate] = useState(false);
  const [candName, setCandName] = useState('');
  const [candModelId, setCandModelId] = useState('');
  const [candEndpoint, setCandEndpoint] = useState('');

  const latestCapabilities: CapabilityActivationSnapshot | null = overview?.latestCapabilities ?? null;
  const otlpConfig = overview?.otlpConfig ?? { endpointUrl: '', credentialSource: 'none' as const };
  const modelRoutes: Array<ModelRoute & { hasSecret?: boolean; secretSource?: string }> = overview?.modelRoutes ?? [];
  const modelComparisons: ModelComparisonReport[] = overview?.modelComparisons ?? [];
  const routeId = credRouteId || modelRoutes[0]?.id || '';

  useEffect(() => {
    setOtlpEndpointInput(overview?.otlpConfig.endpointUrl ?? '');
  }, [overview?.otlpConfig.endpointUrl]);

  /** Runs one write, says how it went and reads the overview again. */
  const run = async (work: () => Promise<string>, failed: string): Promise<void> => {
    setBusy(true);
    try {
      onToast(await work());
      await reload();
    } catch (err) {
      onToast(err instanceof Error ? err.message : failed);
    } finally {
      setBusy(false);
    }
  };

  const probe = () =>
    run(async () => {
      const { snapshot } = await api.probeLiveCapabilities();
      return `Live Capability Probe: ${snapshot.connectedCount}/${snapshot.totalCount} connected`;
    }, 'Capability probe failed');

  const saveModelCreds = async (e: FormEvent) => {
    e.preventDefault();
    await run(async () => {
      await api.updateCapabilityCredentials({
        targetType: 'model_route',
        routeId,
        endpointUrl: credEndpoint,
        apiKey: credApiKey || undefined,
      });
      setCredApiKey('');
      return 'Saved server-side model endpoint & encrypted credentials';
    }, 'Credential update failed');
  };

  const saveOtlpCreds = async (e: FormEvent) => {
    e.preventDefault();
    await run(async () => {
      await api.updateCapabilityCredentials({
        targetType: 'otlp',
        otlpEndpoint: otlpEndpointInput,
        otlpAuthHeader: otlpHeaderInput || undefined,
      });
      setOtlpHeaderInput('');
      return 'Saved OpenTelemetry OTLP collector configuration';
    }, 'OTLP config update failed');
  };

  const addCandidate = async (e: FormEvent) => {
    e.preventDefault();
    if (!candName.trim() || !candModelId.trim()) return;
    await run(async () => {
      await api.addModelCandidate({
        name: candName.trim(),
        modelId: candModelId.trim(),
        role: compareRole,
        endpointUrl: candEndpoint.trim() || undefined,
      });
      setCandName('');
      setCandModelId('');
      setCandEndpoint('');
      setShowAddCandidate(false);
      return 'Added benchmark candidate model';
    }, 'Failed to add candidate');
  };

  const runComparison = () =>
    run(async () => {
      const { report } = await api.compareModelsForRole({ targetRole: compareRole, autoSelect: true });
      return `Model Comparison (${compareRole}): ${humanStatus(report.selectionDecision)}`;
    }, 'Comparison failed');

  return (
    <div className="kp-model-tools">
            <button
              type="button"
              className="cc-btn cc-btn-primary cc-btn-sm"
              style={{ justifyContent: 'center' }}
              disabled={busy || !canGovern}
              onClick={() => void probe()}
            >
              <Activity size={13} />
              Run Live Capability Health Probe
            </button>

            {latestCapabilities ? (
              <>
                <div className="cc-row-meta" style={{ marginTop: 0 }}>
                  Checked {new Date(latestCapabilities.checkedAt).toLocaleTimeString()} ·{' '}
                  <span className="cc-num">
                    {latestCapabilities.connectedCount}/{latestCapabilities.totalCount}
                  </span>{' '}
                  connected
                </div>
                {latestCapabilities.checks.map((chk) => (
                  <div key={chk.id} className="ag-inspector-block">
                    <div className="ag-inspector-row">
                      <strong style={{ fontSize: 'var(--cc-fs-xs)' }}>{chk.name}</strong>
                      <span className={`ag-status ${toneForStatus(chk.status)}`}>{humanStatus(chk.status)}</span>
                    </div>
                    <div className="cc-row-meta cc-mono" style={{ marginTop: 0, fontSize: 'var(--cc-fs-xs)' }}>
                      {chk.endpointOrBinary} · cred={chk.credentialSource} · {chk.latencyMs}ms
                    </div>
                    <div style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-2)' }}>{chk.detail}</div>
                  </div>
                ))}
              </>
            ) : (
              <div className="ag-inspector-block">
                <div style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-2)' }}>
                  Run a live probe to verify Inkling vLLM/SGLang, OSV-Scanner, Trivy, OTLP Collector, Herdr, EROS, GitHub, and OpenHands.
                </div>
              </div>
            )}

            {canGovern && (
              <>
                <form className="ag-inspector-block" onSubmit={(e) => void saveModelCreds(e)}>
                  <strong style={{ fontSize: 'var(--cc-fs-xs)' }}>Connect Remote vLLM / SGLang Endpoint</strong>
                  <select
                    aria-label="Model route to configure"
                    className="cc-select"
                    style={{ fontSize: 'var(--cc-fs-xs)' }}
                    value={routeId}
                    onChange={(e) => setCredRouteId(e.target.value)}
                  >
                    {modelRoutes.map((r) => (
                      <option key={r.id} value={r.id}>
                        {r.name} ({r.secretSource || 'none'})
                      </option>
                    ))}
                  </select>
                  <input
                    aria-label="Remote vLLM endpoint URL"
                    className="cc-input"
                    style={{ fontSize: 'var(--cc-fs-xs)' }}
                    placeholder="https://vllm.autcir.internal:8000"
                    value={credEndpoint}
                    onChange={(e) => setCredEndpoint(e.target.value)}
                  />
                  <input
                    aria-label="Remote inference API key"
                    type="password"
                    className="cc-input"
                    style={{ fontSize: 'var(--cc-fs-xs)' }}
                    placeholder="Bearer API key (sealed server-side)"
                    value={credApiKey}
                    onChange={(e) => setCredApiKey(e.target.value)}
                  />
                  <button type="submit" className="cc-btn cc-btn-sm" disabled={busy}>
                    Save Sealed Endpoint
                  </button>
                </form>

                <form className="ag-inspector-block" onSubmit={(e) => void saveOtlpCreds(e)}>
                  <strong style={{ fontSize: 'var(--cc-fs-xs)' }}>OpenTelemetry OTLP Collector</strong>
                  <div className="cc-row-meta" style={{ marginTop: 0 }}>
                    Credential source: {otlpConfig.credentialSource}
                  </div>
                  <input
                    aria-label="OTLP collector endpoint URL"
                    className="cc-input"
                    style={{ fontSize: 'var(--cc-fs-xs)' }}
                    placeholder="https://otel.autcir.internal/v1/traces"
                    value={otlpEndpointInput}
                    onChange={(e) => setOtlpEndpointInput(e.target.value)}
                  />
                  <input
                    aria-label="OTLP authorization header"
                    type="password"
                    className="cc-input"
                    style={{ fontSize: 'var(--cc-fs-xs)' }}
                    placeholder="Optional OTLP Authorization header"
                    value={otlpHeaderInput}
                    onChange={(e) => setOtlpHeaderInput(e.target.value)}
                  />
                  <button type="submit" className="cc-btn cc-btn-sm" disabled={busy}>
                    Save OTLP Config
                  </button>
                </form>
              </>
            )}
            <div className="ag-inspector-block">
              <strong style={{ fontSize: 'var(--cc-fs-xs)', display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                <FlaskConical size={13} />
                5-Dimension Model Comparison
              </strong>
              <div className="cc-row-meta" style={{ marginTop: 0 }}>
                Inkling-2-Mini remains candidate until a live endpoint beats peers with 100% policy compliance.
              </div>
              <select
                aria-label="Target model role for comparison"
                className="cc-select"
                style={{ fontSize: 'var(--cc-fs-xs)' }}
                value={compareRole}
                onChange={(e) => setCompareRole(e.target.value as ModelRole)}
              >
                <option value="chief_intelligence">Chief Intelligence</option>
                <option value="coding">Coding</option>
                <option value="security">Security</option>
                <option value="fast_reasoning">Fast Reasoning</option>
                <option value="evaluator">Evaluator</option>
                <option value="vision">Vision</option>
              </select>
              <div style={{ display: 'flex', gap: 8 }}>
                <button
                  type="button"
                  className="cc-btn cc-btn-primary cc-btn-sm"
                  style={{ flex: 1, justifyContent: 'center' }}
                  disabled={busy || !canGovern}
                  onClick={() => void runComparison()}
                >
                  Compare Role Models
                </button>
                <button
                  type="button"
                  className="cc-btn cc-btn-sm"
                  onClick={() => setShowAddCandidate((v) => !v)}
                >
                  <Plus size={12} />
                  Add Peer
                </button>
              </div>
            </div>

            {showAddCandidate && (
              <form className="ag-inspector-block" onSubmit={(e) => void addCandidate(e)}>
                <strong style={{ fontSize: 'var(--cc-fs-xs)' }}>Add Competing Candidate ({compareRole})</strong>
                <input
                  className="cc-input"
                  style={{ fontSize: 'var(--cc-fs-xs)' }}
                  placeholder="Display name (e.g. Qwen3-Coder 32B)"
                  value={candName}
                  onChange={(e) => setCandName(e.target.value)}
                  required
                />
                <input
                  className="cc-input"
                  style={{ fontSize: 'var(--cc-fs-xs)' }}
                  placeholder="Model ID (e.g. Qwen/Qwen3-Coder-32B)"
                  value={candModelId}
                  onChange={(e) => setCandModelId(e.target.value)}
                  required
                />
                <input
                  className="cc-input"
                  style={{ fontSize: 'var(--cc-fs-xs)' }}
                  placeholder="Optional OpenAI-compatible endpoint URL"
                  value={candEndpoint}
                  onChange={(e) => setCandEndpoint(e.target.value)}
                />
                <button type="submit" className="cc-btn cc-btn-primary cc-btn-sm" disabled={busy}>
                  Add Candidate
                </button>
              </form>
            )}

            {modelComparisons.length === 0 ? (
              <div className="cc-row-meta" style={{ marginTop: 0 }}>
                Run a role comparison to measure Planning, Coding, Security, Tool Calling, and Evaluation.
              </div>
            ) : (
              modelComparisons.slice(0, 4).map((rep) => (
                <div key={rep.id} className="ag-inspector-block">
                  <div className="ag-inspector-row">
                    <strong style={{ fontSize: 'var(--cc-fs-xs)' }}>{rep.targetRole}</strong>
                    <span className={`ag-status ${toneForStatus(rep.selectionDecision)}`}>
                      {humanStatus(rep.selectionDecision)}
                    </span>
                  </div>
                  <div style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-2)' }}>{rep.rationale}</div>
                  {rep.candidates.map((c) => (
                    <div key={c.routeId} style={{ paddingTop: 8, borderTop: '1px solid var(--cc-border)', fontSize: 'var(--cc-fs-xs)' }}>
                      <div className="ag-inspector-row">
                        <strong className="cc-mono" style={{ fontSize: 'var(--cc-fs-xs)' }}>{c.modelId}</strong>
                        <span className="cc-num" style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-2)' }}>
                          {c.weightedScore}/100 · Policy {c.policyComplianceRate}%
                        </span>
                      </div>
                      <div className="cc-mc-score-bar">
                        <div className="cc-mc-score-fill" style={{ width: `${c.weightedScore}%` }} />
                      </div>
                      <div className="cc-row-meta cc-num" style={{ marginTop: 4 }}>
                        Plan {c.dimensions.planning} · Code {c.dimensions.coding} · Sec {c.dimensions.security} · Tools{' '}
                        {c.dimensions.toolCalling} · Eval {c.dimensions.evaluation}
                      </div>
                      {c.disqualificationReason && (
                        <div className="cc-row-meta" style={{ color: 'var(--cc-warn)' }}>
                          Gate: {c.disqualificationReason}
                        </div>
                      )}
                    </div>
                  ))}
                </div>
              ))
            )}
    </div>
  );
}

/** Whether the portfolio may run on its own yet, and the signals that say so. */
export function AutonomyGate({ onToast }: { onToast: (message: string) => void }): ReactElement {
  const { overview } = useOverview(onToast);
  const readiness: PortfolioReadinessReport | null = overview?.readiness ?? null;
  const signals: PortfolioSignal[] = overview?.signals ?? [];
  return (
    <div className="kp-model-tools">
                <div className="ag-inspector-block">
                  <div className="ag-inspector-row">
                    <strong style={{ fontSize: 'var(--cc-fs-xs)' }}>Portfolio Autonomy Gate</strong>
                    <span className={`ag-status ${toneForStatus(readiness?.status || 'not_yet_proven')}`}>
                      {humanStatus(readiness?.status || 'not_yet_proven')}
                    </span>
                  </div>
                  <div style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-2)' }}>{readiness?.summary}</div>
                  {readiness?.criteria.map((c) => (
                    <div key={c.id} style={{ display: 'flex', alignItems: 'flex-start', gap: 8, fontSize: 'var(--cc-fs-xs)', paddingTop: 4 }}>
                      {c.met ? (
                        <CheckCircle2 size={13} style={{ color: 'var(--cc-ok)', flexShrink: 0, marginTop: 2 }} />
                      ) : (
                        <AlertTriangle size={13} style={{ color: 'var(--cc-warn)', flexShrink: 0, marginTop: 2 }} />
                      )}
                      <div>
                        <div style={{ fontWeight: 500, color: 'var(--cc-text)' }}>{c.label}</div>
                        <div className="cc-row-meta" style={{ marginTop: 0 }}>{c.detail}</div>
                      </div>
                    </div>
                  ))}
                </div>

                <div className="ag-inspector-block">
                  <strong style={{ fontSize: 'var(--cc-fs-xs)' }}>Recent Portfolio Signals ({signals.length})</strong>
                  {signals.length === 0 ? (
                    <span className="cc-row-meta" style={{ marginTop: 0 }}>
                      No repository signals detected yet.
                    </span>
                  ) : (
                    <div className="ag-kv-list">
                      {signals.slice(0, 6).map((s) => (
                        <div key={s.id} className="ag-kv-row">
                          <div style={{ minWidth: 0 }}>
                            <div style={{ fontSize: 'var(--cc-fs-xs)', fontWeight: 500, color: 'var(--cc-text)' }}>
                              {s.title.slice(0, 44)}
                            </div>
                            <div className="cc-row-meta" style={{ marginTop: 0 }}>
                              {s.source} · {s.status}
                            </div>
                          </div>
                          <span className={`ag-status ${s.severity === 'critical' || s.severity === 'high' ? 'danger' : 'warn'}`}>
                            {s.severity}
                          </span>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
    </div>
  );
}
