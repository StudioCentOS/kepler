import { useCallback, useEffect, useState, type ReactElement } from 'react';
import { RefreshCw } from 'lucide-react';
import type { BenchBoard } from '../../../../shared/benchBoard';
import { api } from '../apiClient';
import { EmptyStateCard, ErrorStateCard, ViewSkeleton } from '../components/UiStates';

export interface BenchViewProps {
  embedded?: boolean;
}

/** KS-3: the route table and benchmark metrics per model, read from bench files. */
export function BenchView({ embedded = false }: BenchViewProps): ReactElement {
  const [board, setBoard] = useState<BenchBoard | null>(null);
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(false);

  const load = useCallback(async () => {
    setLoading(true);
    setError('');
    try {
      setBoard(await api.getBenchBoard());
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not read benchmark files.');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const formatBenchState = (state: string): string => {
    if (state === 'fermo') return 'paused';
    return state;
  };

  return (
    <div className={embedded ? 'cc-stack-md' : 'kp-view-page'}>
      {!embedded ? (
        <header className="kp-view-header">
          <div>
            <h1 className="kp-view-title">Model Benchmark</h1>
            <p className="kp-view-subtitle">
              Evaluates which model handles each task category and summarizes real task scores from the benchmark ledger.
            </p>
          </div>
          <div className="kp-view-actions">
            <button type="button" className="cc-btn cc-btn-sm" disabled={loading} onClick={() => void load()}>
              <RefreshCw size={13} aria-hidden="true" /> Refresh
            </button>
          </div>
        </header>
      ) : (
        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 12, flexWrap: 'wrap' }}>
          <div>
            <h2 className="cc-panel-title" style={{ margin: 0 }}>Empirical Model Routing Ledger</h2>
            <p className="cc-panel-sub" style={{ margin: '2px 0 0' }}>
              Observed scores, latency, and provider readiness from local benchmark tables.
            </p>
          </div>
          <button type="button" className="cc-btn cc-btn-sm" disabled={loading} onClick={() => void load()}>
            <RefreshCw size={13} aria-hidden="true" /> Refresh Ledger
          </button>
        </div>
      )}

      {loading && !board && <ViewSkeleton shape="cards" label="Loading benchmark ledger" />}
      {error && <ErrorStateCard message={error} onRetry={() => void load()} retryLabel="Retry" />}

      {board && !board.tableFound && (
        <EmptyStateCard
          title="No Routing Table Recorded"
          description="No benchmark routing table is present yet. Kepler continues using configured model router defaults until a table is generated."
        />
      )}

      {board?.tableFound && (
        <div className="cc-stack-md">
          <p className="cc-row-meta cc-mono">
            Table created {board.tableCreatedAt ?? 'unknown date'}
            {board.lastRun
              ? ` · Last run ${board.lastRun.finishedAt} (exit ${board.lastRun.exitCode ?? 'unknown'}, ${Math.round(board.lastRun.durationMs / 1000)}s)`
              : ' · No recorded run yet'}
            {board.nextRunAt ? ` · Next scheduled ${board.nextRunAt}` : ''}
          </p>

          <section className="cc-panel">
            <div className="cc-panel-head">
              <div>
                <h2 className="cc-panel-title">Results by Model</h2>
                <span className="cc-panel-sub">Observed pass scores and average duration across benchmarked tasks.</span>
              </div>
            </div>
            <div className="cc-panel-body">
              <div className="kp-table-wrap">
                <table className="cc-table">
                  <thead>
                    <tr>
                      <th>Agent</th>
                      <th>Model</th>
                      <th>Routes</th>
                      <th>Avg Score</th>
                      <th>Avg Latency (s)</th>
                      <th>Status</th>
                    </tr>
                  </thead>
                  <tbody>
                    {board.models.map((m) => (
                      <tr key={`${m.agent}/${m.model}`}>
                        <td data-label="Agent">{m.agent}</td>
                        <td data-label="Model" className="cc-mono">{m.model}</td>
                        <td data-label="Routes" className="cc-mono">{m.routes}</td>
                        <td data-label="Avg Score" className="cc-mono">{m.averagePoints ?? '–'}</td>
                        <td data-label="Avg Latency (s)" className="cc-mono">{m.averageSeconds ?? '–'}</td>
                        <td data-label="Status">{formatBenchState(m.state)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </div>
          </section>

          <section className="cc-panel">
            <div className="cc-panel-head">
              <div>
                <h2 className="cc-panel-title">Priority Routes by Task Kind</h2>
                <span className="cc-panel-sub">Ranked model fallback sequence derived from benchmark performance.</span>
              </div>
            </div>
            <div className="cc-panel-body">
              <div className="kp-table-wrap">
                <table className="cc-table">
                  <thead>
                    <tr>
                      <th>Kind</th>
                      <th>Difficulty</th>
                      <th>Duration</th>
                      <th>Ranked Model Order</th>
                    </tr>
                  </thead>
                  <tbody>
                    {board.routes.map((r) => (
                      <tr key={r.key}>
                        <td data-label="Kind">{r.kind}</td>
                        <td data-label="Difficulty">{r.level}</td>
                        <td data-label="Duration" className="cc-mono">{r.duration}</td>
                        <td data-label="Ranked Model Order">
                          {r.entries.map((e, i) => (
                            <span key={`${e.agent}/${e.model}/${i}`} className="cc-mono" style={{ marginRight: 12 }}>
                              {i + 1}. {e.agent} {e.model}
                              {e.points !== undefined ? ` (${e.points} pts)` : ''}
                              {e.state === 'fermo' ? ' [paused]' : ''}
                            </span>
                          ))}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </div>
          </section>
        </div>
      )}

      {board && board.engines.length > 0 && (
        <section className="cc-panel">
          <div className="cc-panel-head">
            <h2 className="cc-panel-title">Provider Readiness</h2>
          </div>
          <div className="cc-panel-body">
            <ul className="vdo-workspace-items">
              {board.engines.map((e) => (
                <li key={e.name}>
                  <span className="cc-mono">{e.name}</span>
                  <span className="cc-row-meta">{formatBenchState(e.state)}</span>
                </li>
              ))}
            </ul>
          </div>
        </section>
      )}
    </div>
  );
}
