import { useCallback, useEffect, useState, type FormEvent, type ReactElement } from 'react';
import {
  AlertTriangle,
  Cpu,
  Database,
  FolderGit2,
  GitBranch,
  Layers,
  Network,
  RefreshCw,
  Search,
  ShieldAlert,
  TestTube2,
} from 'lucide-react';
import type {
  ArchitectureNode,
  DetectedTechnology,
  EngineeringVertical,
  IndexStatus,
  IntelligenceQueryResult,
  Project,
  ProjectIntelligenceIndex,
} from '../../../../shared/commandCenter';
import { useFolderChoice } from '../components/useFolderChoice';
import { api } from '../apiClient';

interface ProjectIntelligencePanelProps {
  project: Project;
  verticals: EngineeringVertical[];
  onRefreshGlobal: () => Promise<void>;
  onToast: (msg: string) => void;
}

type IntelTab =
  | 'overview'
  | 'architecture'
  | 'documents'
  | 'tech_stack'
  | 'modules'
  | 'dependencies'
  | 'apis'
  | 'databases'
  | 'tests'
  | 'health'
  | 'debt';

interface IntelligencePayload {
  repositories: Array<{
    id: string;
    fullName: string;
    provider: 'github' | 'local';
    localPath?: string;
    defaultBranch: string;
    indexStatus: IndexStatus;
    lastIndexedAt?: string;
    indexedCommitSha?: string;
  }>;
  indexes: ProjectIntelligenceIndex[];
  summary: {
    indexedRepositoryCount: number;
    totalFilesIndexed: number;
    totalSymbols: number;
    totalApiEndpoints: number;
    totalDatabaseSchemas: number;
    totalTestSuites: number;
    totalDebtFindings: number;
    totalSecurityFindings: number;
    technologies: DetectedTechnology[];
  };
}

function indexStatusTone(status?: IndexStatus): string {
  if (status === 'indexed') return 'ok';
  if (status === 'indexing' || status === 'queued') return 'accent';
  if (status === 'stale' || status === 'partial') return 'warn';
  if (status === 'failed') return 'danger';
  return '';
}

function nodeLayerX(kind: ArchitectureNode['kind'], indexInLayer: number): { x: number; y: number } {
  const colMap: Record<ArchitectureNode['kind'], number> = {
    application: 28,
    service: 270,
    module: 270,
    api: 270,
    library: 270,
    database: 520,
    external_integration: 520,
    package: 520,
  };
  const x = colMap[kind] ?? 270;
  const y = 26 + indexInLayer * 78;
  return { x, y };
}

export function ProjectIntelligencePanel({
  project,
  verticals,
  onRefreshGlobal,
  onToast,
}: ProjectIntelligencePanelProps): ReactElement {
  const [data, setData] = useState<IntelligencePayload | null>(null);
  const folderChoice = useFolderChoice();
  const [loading, setLoading] = useState(true);
  const [activeTab, setActiveTab] = useState<IntelTab>('overview');
  const [selectedRepoId, setSelectedRepoId] = useState<string>('');
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [fileSearch, setFileSearch] = useState('');
  const [indexingRepoId, setIndexingRepoId] = useState<string | null>(null);
  const [attaching, setAttaching] = useState(false);

  // Intelligence Q&A box
  const [queryText, setQueryText] = useState('');
  const [querying, setQuerying] = useState(false);
  const [queryResult, setQueryResult] = useState<IntelligenceQueryResult | null>(null);

  const loadIntelligence = useCallback(async () => {
    setLoading(true);
    try {
      const res = await api.getProjectIntelligence(project.id);
      setData(res);
      if (res.indexes.length > 0 && !selectedRepoId) {
        setSelectedRepoId(res.indexes[0].repositoryId);
      }
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to load Project Intelligence');
    } finally {
      setLoading(false);
    }
  }, [project.id, onToast, selectedRepoId]);

  useEffect(() => {
    setSelectedRepoId('');
    setSelectedNodeId(null);
    setQueryResult(null);
    void loadIntelligence();
  }, [project.id]); // eslint-disable-line react-hooks/exhaustive-deps

  async function handleAttachWorkspace(): Promise<void> {
    setAttaching(true);
    try {
      const result = await api.chooseAndAttachLocalRepository(project.id, folderChoice.pick);
      if (!result) return;
      const { repository, alreadyAttached } = result;
      await onRefreshGlobal();
      await loadIntelligence();
      setSelectedRepoId(repository.id);
      onToast(
        alreadyAttached
          ? `Workspace repo ${repository.fullName} already attached — ready to index`
          : `Attached local workspace repository ${repository.fullName}`,
      );
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to attach local workspace repository');
    } finally {
      setAttaching(false);
    }
  }

  async function handleIndexRepo(repositoryId: string): Promise<void> {
    setIndexingRepoId(repositoryId);
    try {
      const { index } = await api.indexRepository(repositoryId);
      await onRefreshGlobal();
      await loadIntelligence();
      setSelectedRepoId(repositoryId);
      onToast(
        `Indexed ${index.repositoryFullName} @ ${index.commitSha.slice(0, 10)} (${index.filesIndexed} files, ${index.filesSkippedIncremental} incremental cache hits, ${index.apiCatalog.length} APIs)`,
      );
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Repository indexing failed');
    } finally {
      setIndexingRepoId(null);
    }
  }

  async function handleQuery(e: FormEvent): Promise<void> {
    e.preventDefault();
    if (!queryText.trim()) return;
    setQuerying(true);
    try {
      const res = await api.queryProjectIntelligence(project.id, queryText.trim());
      setQueryResult(res);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Intelligence query failed');
    } finally {
      setQuerying(false);
    }
  }

  const verticalName = (id: string): string => {
    const v = verticals.find((item) => item.id === id);
    return v ? `${v.code} ${v.name}` : id;
  };

  if (loading && !data) {
    return <div className="cc-panel cc-empty">Loading Project Intelligence for {project.key}...</div>;
  }

  const repos = data?.repositories ?? [];
  const indexes = data?.indexes ?? [];
  const activeIndex = indexes.find((i) => i.repositoryId === selectedRepoId) ?? indexes[0] ?? null;
  const summary = data?.summary;

  // Compute interactive SVG layout for Architecture Map
  const indexedDocuments = (activeIndex?.files ?? []).filter(({ path }) =>
    /(?:^|\/)(?:readme|agents|contributing|changelog|security)(?:\.|$)|\.(?:md|mdx|rst|adoc)$/i.test(path));
  const archNodes = activeIndex?.architecture.nodes ?? [];
  const archEdges = activeIndex?.architecture.edges ?? [];
  const columnBuckets = new Map<number, number>();
  const positionedNodes = archNodes.map((node) => {
    const base = nodeLayerX(node.kind, 0);
    const colIdx = columnBuckets.get(base.x) ?? 0;
    columnBuckets.set(base.x, colIdx + 1);
    const pos = nodeLayerX(node.kind, colIdx);
    return { node, x: pos.x, y: pos.y };
  });
  const svgHeight = Math.max(260, Math.max(...[0, ...positionedNodes.map((p) => p.y + 76)]));
  const selectedNode = archNodes.find((n) => n.id === selectedNodeId) ?? archNodes[0] ?? null;

  const filteredFiles = (activeIndex?.files ?? []).filter(
    (f) =>
      !fileSearch.trim() ||
      f.path.toLowerCase().includes(fileSearch.trim().toLowerCase()) ||
      f.symbols.some((s) => s.name.toLowerCase().includes(fileSearch.trim().toLowerCase())),
  );

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      {folderChoice.sheet}
      {/* Provenance & Indexing Control Header */}
      <div className="cc-panel cc-panel-body">
        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'flex-start', flexWrap: 'wrap', gap: 12 }}>
          <div>
            <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
              <span style={{ fontWeight: 600, fontSize: 14 }}>Project Intelligence · {project.key}</span>
              {activeIndex ? (
                <span className={`cc-status ${indexStatusTone(activeIndex.status)}`}>
                  <span className="cc-status-dot" />
                  {activeIndex.status}
                </span>
              ) : (
                <span className="cc-status">
                  <span className="cc-status-dot" />
                  not indexed
                </span>
              )}
            </div>
            <div className="cc-row-meta cc-mono" style={{ marginTop: 4 }}>
              {activeIndex
                ? `Provenance: ${activeIndex.repositoryFullName} (${activeIndex.branch}) @ ${activeIndex.commitSha.slice(0, 12)} · v${activeIndex.version} · Indexed ${new Date(activeIndex.indexedAt).toLocaleString()} (${activeIndex.durationMs}ms)`
                : 'Attach the local workspace repository or connect a GitHub repository and run Index Now to build AST code intelligence.'}
            </div>
          </div>

          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', alignItems: 'center' }}>
            <button
              type="button"
              className="cc-btn cc-btn-sm"
              disabled={attaching}
              onClick={() => void handleAttachWorkspace()}
            >
              <FolderGit2 size={13} /> {attaching ? 'Attaching...' : 'Attach Local Workspace Repo'}
            </button>
            {repos.length > 0 && (
              <>
                <select
                  className="cc-select"
                  style={{ width: 200, padding: '4px 8px', fontSize: 12 }}
                  value={selectedRepoId || repos[0]?.id || ''}
                  onChange={(e) => setSelectedRepoId(e.target.value)}
                  aria-label="Select repository to inspect or index"
                >
                  {repos.map((r) => (
                    <option key={r.id} value={r.id}>
                      {r.fullName} ({r.indexStatus})
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  className="cc-btn cc-btn-sm cc-btn-primary"
                  disabled={Boolean(indexingRepoId)}
                  onClick={() => void handleIndexRepo(selectedRepoId || repos[0].id)}
                >
                  <RefreshCw size={13} /> {indexingRepoId ? 'Indexing AST...' : 'Index Now (Incremental)'}
                </button>
              </>
            )}
          </div>
        </div>

        {/* Intelligence Query Bar */}
        <form onSubmit={handleQuery} style={{ display: 'flex', gap: 8, marginTop: 12, flexWrap: 'wrap' }}>
          <input
            className="cc-input"
            style={{ flex: 1, minWidth: 220 }}
            placeholder="Ask Project Intelligence... (e.g., 'Where is auth and RBAC implemented?', 'Which API endpoints exist?', 'What database engine is used?')"
            value={queryText}
            onChange={(e) => setQueryText(e.target.value)}
            disabled={querying || indexes.length === 0}
          />
          <button
            type="submit"
            className="cc-btn cc-btn-sm"
            disabled={querying || indexes.length === 0 || queryText.trim().length < 3}
          >
            <Search size={13} /> {querying ? 'Querying...' : 'Query Index'}
          </button>
        </form>

        {queryResult && (
          <div className="cc-intel-query-box">
            <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 4 }}>
              Indexed Intelligence Response
              {queryResult.provenance.length > 0 && (
                <span className="cc-mono cc-row-meta" style={{ marginLeft: 8 }}>
                  ({queryResult.provenance.map((p) => `${p.repositoryFullName}@${p.commitSha}`).join(', ')})
                </span>
              )}
            </div>
            <div style={{ whiteSpace: 'pre-wrap', fontSize: 12, color: 'var(--cc-text-2)' }}>{queryResult.answer}</div>
          </div>
        )}
      </div>

      {/* 10 Intelligence Sub-Tabs */}
      <div className="cc-panel">
        <div className="cc-panel-head" style={{ flexWrap: 'wrap' }}>
          <div className="cc-tabs" role="tablist" aria-label="Project Intelligence Sections">
            {(
              [
                ['overview', 'Overview'],
                ['architecture', 'Architecture Map'],
                ['documents', `Documents (${indexedDocuments.length})`],
                ['tech_stack', `Tech Stack (${summary?.technologies.length ?? 0})`],
                ['modules', `Modules (${activeIndex?.filesIndexed ?? 0})`],
                ['dependencies', `Dependencies (${archEdges.length})`],
                ['apis', `API Catalog (${summary?.totalApiEndpoints ?? 0})`],
                ['databases', `Database (${summary?.totalDatabaseSchemas ?? 0})`],
                ['tests', `Tests (${summary?.totalTestSuites ?? 0})`],
                ['health', 'Repo Health'],
                ['debt', `Debt & Security (${(summary?.totalDebtFindings ?? 0) + (summary?.totalSecurityFindings ?? 0)})`],
              ] as Array<[IntelTab, string]>
            ).map(([id, label]) => (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={activeTab === id}
                className={`cc-tab ${activeTab === id ? 'active' : ''}`}
                onClick={() => setActiveTab(id)}
              >
                {label}
              </button>
            ))}
          </div>
        </div>

        <div className="cc-panel-body">
          {!activeIndex ? (
            <div className="cc-empty">
              <strong>No Project Intelligence Index Built Yet</strong>
              Click <strong>Attach Local Workspace Repo</strong> and then <strong>Index Now (Incremental)</strong> to parse TypeScript/Python/Rust ASTs,
              detect real technologies from manifest files, and construct the interactive Architecture Map.
            </div>
          ) : (
            <>
              {/* 1. Overview */}
              {activeTab === 'overview' && (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                  <div className="cc-kpi-grid">
                    <div className="cc-kpi">
                      <div className="cc-kpi-label">Indexed Files</div>
                      <div className="cc-kpi-value cc-num">{summary?.totalFilesIndexed ?? activeIndex.filesIndexed}</div>
                      <div className="cc-kpi-sub">{activeIndex.filesSkippedIncremental} incremental cache hits</div>
                    </div>
                    <div className="cc-kpi">
                      <div className="cc-kpi-label">AST Symbols</div>
                      <div className="cc-kpi-value cc-num">{summary?.totalSymbols ?? 0}</div>
                      <div className="cc-kpi-sub">Functions, classes, types, routes</div>
                    </div>
                    <div className="cc-kpi">
                      <div className="cc-kpi-label">API Endpoints</div>
                      <div className="cc-kpi-value cc-num">{summary?.totalApiEndpoints ?? 0}</div>
                      <div className="cc-kpi-sub">Express / FastAPI / OpenAPI</div>
                    </div>
                    <div className="cc-kpi">
                      <div className="cc-kpi-label">DB / Store Schemas</div>
                      <div className="cc-kpi-value cc-num">{summary?.totalDatabaseSchemas ?? 0}</div>
                      <div className="cc-kpi-sub">SQL / Drizzle / Store entities</div>
                    </div>
                    <div className="cc-kpi">
                      <div className="cc-kpi-label">Test Suites</div>
                      <div className="cc-kpi-value cc-num">{summary?.totalTestSuites ?? 0}</div>
                      <div className="cc-kpi-sub">Mapped to source imports</div>
                    </div>
                    <div className="cc-kpi">
                      <div className="cc-kpi-label">Debt & Security</div>
                      <div className="cc-kpi-value cc-num">
                        {(summary?.totalDebtFindings ?? 0) + (summary?.totalSecurityFindings ?? 0)}
                      </div>
                      <div className="cc-kpi-sub">
                        {summary?.totalSecurityFindings ?? 0} security · {summary?.totalDebtFindings ?? 0} debt
                      </div>
                    </div>
                  </div>

                  <div className="cc-grid-2">
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 6 }}>
                        <Layers size={12} style={{ marginRight: 5, verticalAlign: 'middle' }} />
                        Directory Structure ({activeIndex.directories.length})
                      </div>
                      <div className="kp-table-wrap">
                        <table className="cc-table">
                          <thead>
                            <tr>
                              <th>Directory</th>
                              <th>Role</th>
                              <th>Files</th>
                            </tr>
                          </thead>
                          <tbody>
                            {activeIndex.directories.slice(0, 10).map((d) => (
                              <tr key={d.path}>
                                <td data-label="Directory" className="cc-mono">{d.path}</td>
                                <td data-label="Role">{d.kind}</td>
                                <td data-label="Files" className="cc-num">{d.fileCount}</td>
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      </div>
                    </div>

                    <div>
                      <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 6 }}>
                        <Cpu size={12} style={{ marginRight: 5, verticalAlign: 'middle' }} />
                        Verified Technologies ({activeIndex.technologies.length})
                      </div>
                      <div className="kp-table-wrap">
                        <table className="cc-table">
                          <thead>
                            <tr>
                              <th>Technology</th>
                              <th>Category</th>
                              <th>Evidence File</th>
                            </tr>
                          </thead>
                          <tbody>
                            {activeIndex.technologies.slice(0, 10).map((t) => (
                              <tr key={t.name}>
                                <td data-label="Technology" style={{ fontWeight: 500 }}>{t.name}</td>
                                <td data-label="Category">{t.category}</td>
                                <td data-label="Evidence File" className="cc-mono cc-row-meta">{t.evidenceFile}</td>
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      </div>
                    </div>
                  </div>
                </div>
              )}

              {/* 2. Interactive Navigable SVG Architecture Map */}
              {activeTab === 'architecture' && (
                <div className="cc-intel-arch-grid">
                  <div className="cc-intel-svg-wrap">
                    <div className="cc-row-meta" style={{ marginBottom: 8 }}>
                      <Network size={12} style={{ marginRight: 5, verticalAlign: 'middle' }} />
                      Interactive Architecture Map ({archNodes.length} components · {archEdges.length} verified edges) — click any component node to inspect
                    </div>
                    <svg
                      viewBox={`0 0 740 ${svgHeight}`}
                      className="cc-intel-svg"
                      role="img"
                      aria-label="Project Architecture Map"
                    >
                      <defs>
                        <marker id="cc-arrow" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
                          <path d="M 0 1 L 10 5 L 0 9 z" fill="var(--cc-text-3)" />
                        </marker>
                      </defs>
                      {archEdges.map((edge) => {
                        const from = positionedNodes.find((p) => p.node.id === edge.fromNodeId);
                        const to = positionedNodes.find((p) => p.node.id === edge.toNodeId);
                        if (!from || !to) return null;
                        const x1 = from.x + 190;
                        const y1 = from.y + 28;
                        const x2 = to.x;
                        const y2 = to.y + 28;
                        const midX = (x1 + x2) / 2;
                        return (
                          <g key={edge.id}>
                            <path
                              d={`M ${x1} ${y1} C ${midX} ${y1}, ${midX} ${y2}, ${x2} ${y2}`}
                              fill="none"
                              stroke="var(--cc-border-strong)"
                              strokeWidth="1.5"
                              markerEnd="url(#cc-arrow)"
                            />
                            <text
                              x={midX}
                              y={(y1 + y2) / 2 - 4}
                              textAnchor="middle"
                              fontSize="9"
                              fill="var(--cc-text-3)"
                              fontFamily="var(--cc-font-mono)"
                            >
                              {edge.relation}
                            </text>
                          </g>
                        );
                      })}
                      {positionedNodes.map(({ node, x, y }) => {
                        const active = selectedNode?.id === node.id;
                        return (
                          <g
                            key={node.id}
                            transform={`translate(${x}, ${y})`}
                            style={{ cursor: 'pointer' }}
                            onClick={() => setSelectedNodeId(node.id)}
                            role="button"
                            tabIndex={0}
                            aria-label={`Inspect architecture node ${node.name}`}
                            onKeyDown={(e) => {
                              if (e.key === 'Enter' || e.key === ' ') {
                                e.preventDefault();
                                setSelectedNodeId(node.id);
                              }
                            }}
                          >
                            <rect
                              width="190"
                              height="56"
                              rx="6"
                              fill={active ? 'var(--cc-accent-subtle)' : 'var(--cc-surface-2)'}
                              stroke={active ? 'var(--cc-accent)' : 'var(--cc-border-strong)'}
                              strokeWidth={active ? '1.8' : '1'}
                            />
                            <text x="10" y="21" fontSize="11" fontWeight="600" fill="var(--cc-text)">
                              {node.name.length > 24 ? `${node.name.slice(0, 23)}…` : node.name}
                            </text>
                            <text x="10" y="37" fontSize="9.5" fill="var(--cc-text-3)" fontFamily="var(--cc-font-mono)">
                              {node.kind} · {node.mainFiles.length} file(s)
                            </text>
                            <text x="10" y="49" fontSize="9" fill="var(--cc-text-2)">
                              {node.apis.length > 0 ? `${node.apis.length} APIs` : node.tests.length > 0 ? `${node.tests.length} tests` : node.competentVerticalIds.slice(0, 2).join(', ')}
                            </text>
                          </g>
                        );
                      })}
                    </svg>
                  </div>

                  {/* Selected Node Inspector */}
                  <div className="cc-brain-step-card">
                    {selectedNode ? (
                      <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
                        <div>
                          <div style={{ fontWeight: 600, fontSize: 13 }}>{selectedNode.name}</div>
                          <div className="cc-row-meta cc-mono">{selectedNode.kind} · {selectedNode.id}</div>
                        </div>
                        <div style={{ fontSize: 12, color: 'var(--cc-text-2)' }}>{selectedNode.description}</div>

                        <div>
                          <div style={{ fontWeight: 600, fontSize: 11, marginBottom: 4 }}>Competent Verticals</div>
                          <div className="cc-row-meta">{selectedNode.competentVerticalIds.map(verticalName).join(' · ')}</div>
                        </div>

                        <div>
                          <div style={{ fontWeight: 600, fontSize: 11, marginBottom: 4 }}>Dependencies & Dependents</div>
                          {archEdges
                            .filter((e) => e.fromNodeId === selectedNode.id || e.toNodeId === selectedNode.id)
                            .map((e) => {
                              const outgoing = e.fromNodeId === selectedNode.id;
                              const other = archNodes.find((n) => n.id === (outgoing ? e.toNodeId : e.fromNodeId));
                              return (
                                <div key={e.id} className="cc-row-meta cc-mono" style={{ padding: '2px 0' }}>
                                  {outgoing ? '→' : '←'} {e.relation}: {other?.name ?? (outgoing ? e.toNodeId : e.fromNodeId)} ({e.evidenceFile})
                                </div>
                              );
                            })}
                        </div>

                        <div>
                          <div style={{ fontWeight: 600, fontSize: 11, marginBottom: 4 }}>Main Files ({selectedNode.mainFiles.length})</div>
                          {selectedNode.mainFiles.slice(0, 8).map((fp) => (
                            <div key={fp} className="cc-row-meta cc-mono" style={{ padding: '1px 0' }}>{fp}</div>
                          ))}
                        </div>

                        {selectedNode.apis.length > 0 && (
                          <div>
                            <div style={{ fontWeight: 600, fontSize: 11, marginBottom: 4 }}>Exposed APIs ({selectedNode.apis.length})</div>
                            {selectedNode.apis.slice(0, 6).map((ep) => (
                              <div key={ep} className="cc-row-meta cc-mono">{ep}</div>
                            ))}
                          </div>
                        )}

                        {selectedNode.tests.length > 0 && (
                          <div>
                            <div style={{ fontWeight: 600, fontSize: 11, marginBottom: 4 }}>Protecting Tests ({selectedNode.tests.length})</div>
                            {selectedNode.tests.slice(0, 6).map((tf) => (
                              <div key={tf} className="cc-row-meta cc-mono">{tf}</div>
                            ))}
                          </div>
                        )}
                      </div>
                    ) : (
                      <div className="cc-empty">Click any architecture node to inspect its files, dependencies, APIs, and tests.</div>
                    )}
                  </div>
                </div>
              )}

              {/* 3. Tech Stack */}
              {activeTab === 'tech_stack' && (
                <div className="kp-table-wrap">
                  <table className="cc-table">
                    <thead>
                      <tr>
                        <th>Technology</th>
                        <th>Category</th>
                        <th>Evidence File</th>
                        <th>Verification Detail</th>
                        <th>Confidence</th>
                      </tr>
                    </thead>
                    <tbody>
                      {activeIndex.technologies.map((tech) => (
                        <tr key={`${tech.name}-${tech.evidenceFile}`}>
                          <td data-label="Technology" style={{ fontWeight: 600 }}>{tech.name}</td>
                          <td data-label="Category">{tech.category}</td>
                          <td data-label="Evidence File" className="cc-mono">{tech.evidenceFile}</td>
                          <td data-label="Verification Detail" className="cc-row-meta">{tech.evidenceDetail}</td>
                          <td data-label="Confidence" className="cc-num">{Math.round(tech.confidence * 100)}%</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}

              {/* 4. Module Explorer */}
              {activeTab === 'modules' && (
                <div>
                  <div style={{ marginBottom: 10 }}>
                    <input
                      className="cc-input"
                      placeholder="Filter indexed files or AST symbols (e.g., 'auth', 'router', 'store')..."
                      value={fileSearch}
                      onChange={(e) => setFileSearch(e.target.value)}
                    />
                  </div>
                  <div className="kp-table-wrap">
                    <table className="cc-table">
                      <thead>
                        <tr>
                          <th>File Path</th>
                          <th>Kind</th>
                          <th>Language</th>
                          <th>Symbols</th>
                          <th>Imports</th>
                        </tr>
                      </thead>
                      <tbody>
                        {filteredFiles.slice(0, 60).map((f) => (
                          <tr key={f.path}>
                            <td data-label="File Path">
                              <div className="cc-mono" style={{ fontWeight: 500 }}>{f.path}</div>
                              {f.symbols.length > 0 && (
                                <div className="cc-row-meta cc-mono">
                                  {f.symbols.slice(0, 4).map((s) => `${s.kind}:${s.name}`).join(', ')}
                                  {f.symbols.length > 4 ? ` (+${f.symbols.length - 4})` : ''}
                                </div>
                              )}
                            </td>
                            <td data-label="Kind">{f.kind}</td>
                            <td data-label="Language" className="cc-mono">{f.language}</td>
                            <td data-label="Symbols" className="cc-num">{f.symbols.length}</td>
                            <td data-label="Imports" className="cc-num">{f.imports.length}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                </div>
              )}

              {/* 5. Dependency Graph */}
              {activeTab === 'documents' && (
                <section aria-label="Indexed repository documents">
                  <h3>Repository documentation</h3>
                  <p>{activeIndex.repositoryFullName} · <code>{activeIndex.commitSha}</code></p>
                  {indexedDocuments.length === 0 ? <p>No documents were found in this index.</p> :
                    <ul>{indexedDocuments.slice(0, 100).map((file) => <li key={file.path}><code>{file.path}</code></li>)}</ul>}
                  {indexedDocuments.length > 100 && <p>Showing 100 of {indexedDocuments.length} paths.</p>}
                </section>
              )}

              {activeTab === 'dependencies' && (
                <div className="kp-table-wrap">
                  <table className="cc-table">
                    <thead>
                      <tr>
                        <th>From Component</th>
                        <th>Relation</th>
                        <th>To Component</th>
                        <th>Evidence File</th>
                        <th>Detail</th>
                      </tr>
                    </thead>
                    <tbody>
                      {archEdges.map((edge) => {
                        const from = archNodes.find((n) => n.id === edge.fromNodeId);
                        const to = archNodes.find((n) => n.id === edge.toNodeId);
                        return (
                          <tr key={edge.id}>
                            <td data-label="From Component" style={{ fontWeight: 500 }}>{from?.name ?? edge.fromNodeId}</td>
                            <td data-label="Relation" className="cc-mono">{edge.relation}</td>
                            <td data-label="To Component" style={{ fontWeight: 500 }}>{to?.name ?? edge.toNodeId}</td>
                            <td data-label="Evidence File" className="cc-mono">{edge.evidenceFile}</td>
                            <td data-label="Detail" className="cc-row-meta">{edge.evidenceDetail}</td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>
              )}

              {/* 6. API Catalog */}
              {activeTab === 'apis' && (
                activeIndex.apiCatalog.length === 0 ? (
                  <div className="cc-empty">No HTTP API routes discovered in this repository.</div>
                ) : (
                  <div className="kp-table-wrap">
                    <table className="cc-table">
                      <thead>
                        <tr>
                          <th>Method</th>
                          <th>Endpoint Path</th>
                          <th>Framework</th>
                          <th>Location</th>
                          <th>Auth</th>
                        </tr>
                      </thead>
                      <tbody>
                        {activeIndex.apiCatalog.slice(0, 100).map((apiEp, idx) => (
                          <tr key={`${apiEp.method}-${apiEp.path}-${idx}`}>
                            <td data-label="Method" className="cc-mono" style={{ fontWeight: 600 }}>{apiEp.method}</td>
                            <td data-label="Endpoint Path" className="cc-mono">{apiEp.path}</td>
                            <td data-label="Framework">{apiEp.framework}</td>
                            <td data-label="Location" className="cc-mono cc-row-meta">{apiEp.filePath}:{apiEp.line}</td>
                            <td data-label="Auth">{apiEp.authProtected === false ? 'Public' : 'Protected'}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                )
              )}

              {/* 7. Database Catalog */}
              {activeTab === 'databases' && (
                activeIndex.databaseCatalog.length === 0 ? (
                  <div className="cc-empty">No SQL tables, ORM models, or persistence schemas discovered.</div>
                ) : (
                  <div className="kp-table-wrap">
                    <table className="cc-table">
                      <thead>
                        <tr>
                          <th>Schema / Entity</th>
                          <th>Engine</th>
                          <th>Kind</th>
                          <th>Fields</th>
                          <th>Source File</th>
                        </tr>
                      </thead>
                      <tbody>
                        {activeIndex.databaseCatalog.map((db, idx) => (
                          <tr key={`${db.name}-${idx}`}>
                            <td data-label="Schema / Entity" style={{ fontWeight: 600 }}>
                              <Database size={12} style={{ marginRight: 5, verticalAlign: 'middle' }} />
                              {db.name}
                            </td>
                            <td data-label="Engine">{db.engine}</td>
                            <td data-label="Kind" className="cc-mono">{db.kind}</td>
                            <td data-label="Fields" className="cc-mono cc-row-meta">{db.fields.slice(0, 8).join(', ') || '—'}</td>
                            <td data-label="Source File" className="cc-mono">{db.filePath}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                )
              )}

              {/* 8. Test Coverage Map */}
              {activeTab === 'tests' && (
                activeIndex.testCatalog.length === 0 ? (
                  <div className="cc-empty">No automated test files discovered in this repository.</div>
                ) : (
                  <div className="kp-table-wrap">
                    <table className="cc-table">
                      <thead>
                        <tr>
                          <th>Test File</th>
                          <th>Framework</th>
                          <th>Test Cases</th>
                          <th>Covered Local Modules</th>
                        </tr>
                      </thead>
                      <tbody>
                        {activeIndex.testCatalog.map((t) => (
                          <tr key={t.testFile}>
                            <td data-label="Test File" className="cc-mono" style={{ fontWeight: 500 }}>
                              <TestTube2 size={12} style={{ marginRight: 5, verticalAlign: 'middle' }} />
                              {t.testFile}
                            </td>
                            <td data-label="Framework">{t.framework}</td>
                            <td data-label="Test Cases" className="cc-num">{t.testCount}</td>
                            <td data-label="Covered Local Modules" className="cc-mono cc-row-meta">{t.coveredFiles.slice(0, 6).join(', ') || 'Indirect / integration'}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                )
              )}

              {/* 9. Repository Health */}
              {activeTab === 'health' && (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
                  <div className="cc-grid-2">
                    <div className="cc-brain-step-card">
                      <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 6 }}>
                        <GitBranch size={12} style={{ marginRight: 5, verticalAlign: 'middle' }} />
                        Git & Index Provenance
                      </div>
                      <div className="cc-row-meta cc-mono">Repository: {activeIndex.repositoryFullName}</div>
                      <div className="cc-row-meta cc-mono">Source Mode: {activeIndex.sourceType}</div>
                      <div className="cc-row-meta cc-mono">Branch: {activeIndex.branch}</div>
                      <div className="cc-row-meta cc-mono">Commit SHA: {activeIndex.commitSha}</div>
                      <div className="cc-row-meta">Working Tree: {activeIndex.workingTreeDirty ? 'Dirty (uncommitted local edits)' : 'Clean'}</div>
                      <div className="cc-row-meta">Excluded Paths: {activeIndex.excludePatterns.join(', ')}</div>
                    </div>
                    <div className="cc-brain-step-card">
                      <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 6 }}>
                        Configuration Inventory ({activeIndex.configFiles.length})
                      </div>
                      {activeIndex.configFiles.slice(0, 12).map((cf) => (
                        <div key={cf} className="cc-row-meta cc-mono">{cf}</div>
                      ))}
                    </div>
                  </div>
                  {activeIndex.partialErrors.length > 0 && (
                    <div className="cc-alert warn">
                      <strong>Partial scan warnings ({activeIndex.partialErrors.length}):</strong>
                      {activeIndex.partialErrors.map((e, i) => (
                        <div key={i} className="cc-mono">{e}</div>
                      ))}
                    </div>
                  )}
                </div>
              )}

              {/* 10. Technical Debt & Security */}
              {activeTab === 'debt' && (
                <div className="cc-grid-2">
                  <div>
                    <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 6 }}>
                      <ShieldAlert size={12} style={{ marginRight: 5, verticalAlign: 'middle' }} />
                      Static Security Findings ({activeIndex.securityFindings.length})
                    </div>
                    {activeIndex.securityFindings.length === 0 ? (
                      <div className="cc-empty">Zero static security red flags detected in indexed sources.</div>
                    ) : (
                      activeIndex.securityFindings.map((f) => (
                        <div key={f.id} className="cc-brain-step-card" style={{ marginBottom: 8 }}>
                          <div style={{ display: 'flex', justifyContent: 'space-between', gap: 6 }}>
                            <span className="cc-mono" style={{ fontWeight: 600, fontSize: 11 }}>{f.filePath}{f.line ? `:${f.line}` : ''}</span>
                            <span className={`cc-status ${f.severity === 'high' ? 'danger' : 'warn'}`}>{f.severity}</span>
                          </div>
                          <div className="cc-row-meta" style={{ marginTop: 3, color: 'var(--cc-text-2)' }}>{f.summary}</div>
                        </div>
                      ))
                    )}
                  </div>
                  <div>
                    <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 6 }}>
                      <AlertTriangle size={12} style={{ marginRight: 5, verticalAlign: 'middle' }} />
                      Technical Debt Notes ({activeIndex.technicalDebtFindings.length})
                    </div>
                    {activeIndex.technicalDebtFindings.length === 0 ? (
                      <div className="cc-empty">No TODO/FIXME or oversized-module debt markers found.</div>
                    ) : (
                      activeIndex.technicalDebtFindings.slice(0, 30).map((f) => (
                        <div key={f.id} className="cc-brain-step-card" style={{ marginBottom: 8 }}>
                          <div style={{ display: 'flex', justifyContent: 'space-between', gap: 6 }}>
                            <span className="cc-mono" style={{ fontWeight: 600, fontSize: 11 }}>{f.filePath}{f.line ? `:${f.line}` : ''}</span>
                            <span className={`cc-status ${f.severity === 'high' ? 'danger' : f.severity === 'medium' ? 'warn' : ''}`}>{f.severity}</span>
                          </div>
                          <div className="cc-row-meta" style={{ marginTop: 3, color: 'var(--cc-text-2)' }}>{f.summary}</div>
                        </div>
                      ))
                    )}
                  </div>
                </div>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
