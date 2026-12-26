import { useEffect, useMemo, useRef, useState } from 'react';
import { Background, Controls, Handle, MarkerType, MiniMap, Position, ReactFlow, type Connection, type Edge, type Node, type NodeProps, type ReactFlowInstance } from '@xyflow/react';
import { ArrowDownToLine, Box, FlaskConical, FolderOpen, GitFork, Play, Plus, Redo2, Undo2, Zap } from 'lucide-react';
import type { BrainSession, Project } from '../../../../shared/commandCenter';
import { workflowParents, type WorkflowSummary, type N8nDraft, type WorkflowGraph, type WorkflowNodeSpec, type WorkflowRun } from '../../../../shared/workflows';
import { api } from '../apiClient';
import { useAsk } from '../components/InstallConfirm';
import { removal } from '../installSummary';
import { ConfirmDialog, EmptyStateCard, ErrorStateCard } from '../components/UiStates';
import '@xyflow/react/dist/style.css';
import './workflows.css';

type CanvasNode = Node<{ spec: WorkflowNodeSpec; config: Record<string, string> }, 'kepler'>;
const emptyGraph: WorkflowGraph = { nodes: [], edges: [] };
const edgeId = (edge: WorkflowGraph['edges'][number]) => `${edge.source}:${edge.target}`;

function WorkflowTile({ data, selected }: NodeProps<CanvasNode>) {
  const { spec } = data;
  const Icon = spec.category === 'Triggers' ? Zap : spec.type === 'output' ? ArrowDownToLine : Box;
  return (
    <div className="kw-tile" data-selected={selected}>
      {spec.input && <Handle type="target" position={Position.Left} />}
      <span className="kw-node-category"><Icon size={14} />{spec.category}</span>
      <strong>{spec.label}</strong>
      {spec.type !== 'output' && <Handle type="source" position={Position.Right} />}
    </div>
  );
}

const nodeTypes = { kepler: WorkflowTile };
const tileSize = { width: 184, height: 64 };
const edgeDefaults = { markerEnd: { type: MarkerType.ArrowClosed, color: 'var(--kw-blue)' } };

/** The whole drawing in view, never larger than life. */
const FIT = { padding: 0.18, maxZoom: 1 };

function canConnect(graph: WorkflowGraph, { source, target }: WorkflowGraph['edges'][number]) {
  const from = graph.nodes.find((node) => node.id === source);
  const to = graph.nodes.find((node) => node.id === target);
  const parents = workflowParents(graph.edges);
  const input = parents.get(target) ?? [];
  if (!from || !to || from.type === 'output' || to.type === 'manual' ||
      input.length >= (to.type === 'merge' ? 8 : 1) || input.includes(source)) return false;
  const seen = new Set<string>();
  const pending = [source];
  while (pending.length) {
    const ancestor = pending.pop()!;
    if (ancestor === target) return false;
    if (seen.has(ancestor)) continue;
    seen.add(ancestor);
    pending.push(...(parents.get(ancestor) ?? []));
  }
  return true;
}

export function WorkflowsView({ projects, missions, focusedProjectId, onBrain, initialBrief, active = true }: { projects: Project[]; missions: { id: string; projectId?: string; title: string; paneId: string; state: string; worktreeClosedAt?: string }[]; focusedProjectId?: string; onBrain: (projectId: string, sessionId?: string) => void; initialBrief?: { projectId: string; text: string }; active?: boolean }) {
  const { ask, question } = useAsk();
  const [n8nBindings, setN8nBindings] = useState<{ key: string; label?: string; testAvailable: boolean }[]>([]);
  const [n8nAuthoring, setN8nAuthoring] = useState(false);
  const [n8nGeneration, setN8nGeneration] = useState(false);
  const [n8nBrief, setN8nBrief] = useState('');
  const [n8nDraftName, setN8nDraftName] = useState('');
  const [n8nDrafts, setN8nDrafts] = useState<N8nDraft[]>([]);
  const [n8nSelectedDraftId, setN8nSelectedDraftId] = useState('');
  const [n8nExecutionId, setN8nExecutionId] = useState('');
  const [n8nSample, setN8nSample] = useState('{}');
  const selectedN8nDraft = n8nDrafts.find((draft) => draft.id === n8nSelectedDraftId) ?? n8nDrafts[0];
  const [catalog, setCatalog] = useState<WorkflowNodeSpec[]>([]);
  const [workflows, setWorkflows] = useState<WorkflowSummary[]>([]);
  const [projectId, setProjectId] = useState(focusedProjectId ?? '');
  const activeProject = projectId || projects[0]?.id || '';
  const [missionGrants, setMissionGrants] = useState<{ id: string; missionId: string; paneId: string }[]>([]);
  const [targetMissionId, setTargetMissionId] = useState('');
  const availableMissions = missions.filter((mission) =>
    mission.projectId === activeProject && mission.state !== 'stopped' && !mission.worktreeClosedAt);
  const targetMission = availableMissions.find((mission) => mission.id === targetMissionId);
  const [definition, setDefinition] = useState<WorkflowSummary>();
  const [graph, setGraph] = useState(emptyGraph);
  const [name, setName] = useState('Untitled workflow');
  const [selection, setSelection] = useState<string[]>([]);
  const [edgeSelection, setEdgeSelection] = useState<string[]>([]);
  const [sourceId, setSourceId] = useState('');
  const [tab, setTab] = useState<'Editor' | 'Executions' | 'Test'>('Editor');
  const [run, setRun] = useState<WorkflowRun>();
  const [runs, setRuns] = useState<WorkflowRun[]>([]);
  const [input, setInput] = useState('{}');
  const [scheduleMinutes, setScheduleMinutes] = useState('60');
  const [proposalBrief, setProposalBrief] = useState('');
  const [proposalTestAvailable, setProposalTestAvailable] = useState<boolean>();
  const [brainPrompt, setBrainPrompt] = useState('');
  const [brainSession, setBrainSession] = useState<BrainSession>();
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  const [validation, setValidation] = useState<{ graph: WorkflowGraph; message: string }>();
  const [ready, setReady] = useState(false);
  const [pendingConfirm, setPendingConfirm] = useState<{
    title: string;
    description: string;
    confirmLabel: string;
    tone?: 'default' | 'danger';
    action: () => void | Promise<void>;
  } | null>(null);
  const [grid, setGrid] = useState(true);
  const [past, setPast] = useState<WorkflowGraph[]>([]);
  const [future, setFuture] = useState<WorkflowGraph[]>([]);
  const clipboard = useRef<WorkflowGraph | null>(null);
  const moveStart = useRef<WorkflowGraph | null>(null);
  const flow = useRef<ReactFlowInstance<CanvasNode, Edge> | null>(null);
  const selected = graph.nodes.find((node) => node.id === selection[0]);
  const spec = catalog.find((item) => item.type === selected?.type);
  const dirty = name !== (definition?.name ?? 'Untitled workflow') || JSON.stringify(graph) !== JSON.stringify(definition?.draft ?? emptyGraph);

  useEffect(() => {
    if (!focusedProjectId || focusedProjectId === activeProject) return;
    requestOpenWithDiscardGuard(() => {
      applyOpenWorkflow();
      setProjectId(focusedProjectId);
    });
    // Project navigation respects the editor's unsaved-changes confirmation.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focusedProjectId]);

  useEffect(() => {
    let current = true;
    setN8nBindings([]);
    setN8nAuthoring(false);
    setN8nGeneration(false);
    setN8nDrafts([]);
    setN8nSelectedDraftId('');
    setN8nExecutionId('');
    setN8nDraftName('');
    setProposalTestAvailable(undefined);
    if (activeProject) void api.listN8nBindings(activeProject).then(({ bindings, authoring, generation, drafts }) => {
      if (!current) return;
      setN8nBindings(bindings);
      setN8nAuthoring(authoring);
      setN8nGeneration(generation);
      setN8nDrafts(drafts);
    }).catch((error: Error) => { if (current) setProblem(error.message); });
    return () => { current = false; };
  }, [activeProject]);

  useEffect(() => {
    const brief = initialBrief?.projectId === activeProject ? initialBrief.text : '';
    setProposalBrief(brief);
    setN8nBrief(brief);
  }, [activeProject, initialBrief]);

  useEffect(() => {
    let active = true;
    void api.listWorkflows().then((result) => {
      if (!active) return;
      setCatalog(result.nodes);
      setWorkflows(result.workflows);
      setReady(true);
    }).catch((error: Error) => { if (active) setProblem(error.message); });
    return () => { active = false; };
  }, []);

  useEffect(() => {
    setMissionGrants([]);
    if (!definition?.id || tab !== 'Test' || availableMissions.length === 0) return;
    let active = true;
    const refresh = () => void api.listMissionWorkflowGrants(definition.id).then(({ grants }) => {
      if (active) setMissionGrants(grants);
    }).catch(() => undefined);
    refresh();
    const timer = window.setInterval(refresh, 8000);
    return () => { active = false; window.clearInterval(timer); };
  }, [definition?.id, tab, availableMissions.length]);

  useEffect(() => {
    if (!definition || tab !== 'Executions') return;
    let active = true;
    const refresh = () => void api.workflowRuns(definition.id).then(({ runs: next }) => {
      if (active) setRuns(next);
    }).catch((error: Error) => { if (active) setProblem(error.message); });
    refresh();
    const timer = window.setInterval(refresh, 4000);
    return () => { active = false; window.clearInterval(timer); };
  }, [definition?.id, tab]);

  useEffect(() => {
    if (run?.status !== 'running') return;
    let active = true;
    const refresh = () => void api.workflowRun(run.workflowId, run.id).then(({ run: next }) => {
      if (!active) return;
      setRun((current) => current?.id === next.id && current.status === 'running' ? next : current);
      setRuns((items) => items.map((item) => item.id === next.id ? next : item));
    }).catch((error: Error) => { if (active) setProblem(error.message); });
    const timer = window.setInterval(refresh, 900);
    return () => { active = false; window.clearInterval(timer); };
  }, [run?.id, run?.status, run?.workflowId]);

  function applyOpenWorkflow(workflow?: WorkflowSummary) {
    setDefinition(workflow);
    setScheduleMinutes(String(workflow?.schedule?.intervalMinutes ?? 60));
    setProposalTestAvailable(undefined);
    setGraph(workflow?.draft ?? emptyGraph);
    setName(workflow?.name ?? 'Untitled workflow');
    setSelection([]);
    setEdgeSelection([]);
    setSourceId('');
    setPast([]);
    setFuture([]);
    setRun(undefined);
    setBrainPrompt('');
    setBrainSession(undefined);
    setRuns([]);
    setProblem('');
    setValidation(undefined);
    setTab('Editor');
  }

  function requestOpenWithDiscardGuard(onProceed: () => void) {
    if (!dirty) {
      onProceed();
      return;
    }
    setPendingConfirm({
      title: 'Discard Unsaved Workflow Changes?',
      description: 'Proceeding will discard unsaved edits to the active workflow draft.',
      confirmLabel: 'Discard Changes',
      tone: 'danger',
      action: onProceed,
    });
  }

  async function draftFromBrief() {
    const { proposal } = await api.proposeWorkflow(activeProject, proposalBrief);
    const applyProposal = () => {
      applyOpenWorkflow();
      setName(proposal.name);
      setGraph(proposal.graph);
      setProposalTestAvailable(proposal.testAvailable);
      if (proposal.intervalMinutes !== undefined) setScheduleMinutes(String(proposal.intervalMinutes));
    };
    requestOpenWithDiscardGuard(applyProposal);
  }

  function openN8nRelay(binding: string) {
    if (!binding || !n8nBindings.some((entry) => entry.key === binding)) return;
    requestOpenWithDiscardGuard(() => {
      applyOpenWorkflow();
      const ids = [crypto.randomUUID(), crypto.randomUUID(), crypto.randomUUID()];
      setName(`n8n · ${binding}`);
      setGraph({
        nodes: [
          { id: ids[0], type: 'manual', version: 1, position: { x: 30, y: 80 }, config: {} },
          { id: ids[1], type: 'n8n-workflow', version: 1, position: { x: 270, y: 80 }, config: { binding } },
          { id: ids[2], type: 'output', version: 1, position: { x: 510, y: 80 }, config: {} },
        ],
        edges: [{ source: ids[0], target: ids[1] }, { source: ids[1], target: ids[2] }],
      });
      setSelection([ids[1]]);
    });
  }

  function edit(next: WorkflowGraph) {
    setPast((items) => [...items.slice(-39), graph]);
    setFuture([]);
    setGraph(next);
  }

  function undo() {
    const previous = past.at(-1);
    if (!previous) return;
    setFuture([graph, ...future]);
    setPast(past.slice(0, -1));
    setGraph(previous);
  }

  function redo() {
    const next = future[0];
    if (!next) return;
    setPast([...past, graph]);
    setFuture(future.slice(1));
    setGraph(next);
  }

  function addNode(item: WorkflowNodeSpec, position?: { x: number; y: number }) {
    if (graph.nodes.length >= 24) return;
    const id = crypto.randomUUID();
    const next = {
      ...graph,
      nodes: [...graph.nodes, {
        id, type: item.type, version: item.version, config: {},
        position: position ?? { x: 45 + (graph.nodes.length % 3) * 230, y: 80 + Math.floor(graph.nodes.length / 3) * 130 },
      }],
    };
    // A step chosen from the list goes on from the selected one. A step dropped on the drawing stays free.
    const link = { source: selection[0], target: id };
    edit(!position && link.source && canConnect(next, link) ? { ...next, edges: [...next.edges, link] } : next);
    setSelection([id]);
    setTab('Editor');
    if (!position) requestAnimationFrame(() => requestAnimationFrame(() => { void flow.current?.fitView(FIT); }));
  }

  function connect({ source, target }: Pick<Connection, 'source' | 'target'>) {
    const connection = { source, target };
    if (!canConnect(graph, connection)) return;
    edit({ ...graph, edges: [...graph.edges, connection] });
    setSourceId('');
  }

  function arrange() {
    const columns = new Map<number, number>();
    const parents = workflowParents(graph.edges);
    const depths = new Map<string, number>();
    const depthOf = (id: string): number => {
      const known = depths.get(id);
      if (known !== undefined) return known;
      const depth = Math.max(0, ...(parents.get(id) ?? []).map((parent) => depthOf(parent) + 1));
      depths.set(id, depth);
      return depth;
    };
    const nodes = graph.nodes.map((node) => {
      const depth = depthOf(node.id);
      const row = columns.get(depth) ?? 0;
      columns.set(depth, row + 1);
      return { ...node, position: { x: depth * 230 + 30, y: row * 120 + 40 } };
    });
    edit({ ...graph, nodes });
    requestAnimationFrame(() => { void flow.current?.fitView(FIT); });
  }

  async function save() {
    const { workflow } = await api.saveWorkflow({ id: definition?.id, projectId: activeProject, revision: definition?.revision ?? 0, name, graph });
    updateWorkflow(workflow);
    return workflow;
  }

  function updateWorkflow(workflow: WorkflowSummary) {
    setGraph(workflow.draft);
    setDefinition(workflow);
    setName(workflow.name);
    setWorkflows((items) => [workflow, ...items.filter((item) => item.id !== workflow.id)]);
  }

  async function perform(action: () => Promise<unknown>) {
    setProblem('');
    setBusy(true);
    try { await action(); }
    catch (error) { setProblem((error as Error).message); }
    finally { setBusy(false); }
  }

  async function askBrain() {
    const session = brainSession ?? (await api.createBrainSession({ title: `Workflow · ${name}`, projectId: activeProject })).session;
    setBrainSession(session);
    const description = graph.nodes.map((node, index) => {
      const parent = graph.edges.find((edge) => edge.target === node.id);
      const parentIndex = graph.nodes.findIndex((entry) => entry.id === parent?.source);
      return `${index + 1}. ${node.type} v${node.version}${parentIndex >= 0 ? ` (from ${parentIndex + 1})` : ''}`;
    }).join('\n');
    const result = await api.sendBrainMessage(session.id, {
      projectId: activeProject,
      createTasks: false,
      content: `${brainPrompt.trim()}

Workflow: ${name}
${description}`,
    });
    setBrainSession(result.session);
    setBrainPrompt('');
  }

  async function execute(mode: 'test' | 'published') {
    const workflow = mode === 'test' && (!definition || dirty) ? await save() : definition;
    if (!workflow) return;
    const result = await api.runWorkflow(workflow.id, {
      mode, revision: workflow.revision, input, runId: crypto.randomUUID(),
      missionSessionId: mode === 'published' ? targetMission?.id : undefined,
    });
    setRun(result.run);
    setRuns((items) => [result.run, ...items.filter((item) => item.id !== result.run.id)]);
  }

  function showSchedule({ workflow }: Awaited<ReturnType<typeof api.scheduleWorkflow>>) {
    setDefinition(workflow);
    setWorkflows((items) => items.map((item) => item.id === workflow.id ? workflow : item));
  }

  async function startSchedule() {
    if (!definition) return;
    showSchedule(await api.scheduleWorkflow(definition.id, {
      revision: definition.revision, intervalMinutes: Number(scheduleMinutes), input,
    }));
  }

  async function stopSchedule() {
    if (definition) showSchedule(await api.unscheduleWorkflow(definition.id));
  }

  const nodes = useMemo<CanvasNode[]>(() => graph.nodes.flatMap((node) => {
    const item = catalog.find((entry) => entry.type === node.type);
    return item ? [{
      id: node.id, type: 'kepler', position: node.position, selected: selection.includes(node.id),
      ...tileSize, measured: tileSize,
      handles: [
        ...(item.input ? [{ id: null, type: 'target' as const, position: Position.Left, x: -5, y: 27, width: 10, height: 10 }] : []),
        ...(item.type !== 'output' ? [{ id: null, type: 'source' as const, position: Position.Right, x: 179, y: 27, width: 10, height: 10 }] : []),
      ],
      data: { spec: item, config: node.config },
    }] : [];
  }), [graph.nodes, catalog, selection]);
  const edges = useMemo<Edge[]>(() => graph.edges.map((edge) => ({
    ...edge, id: edgeId(edge), selected: edgeSelection.includes(edgeId(edge)), type: 'smoothstep',
  })), [graph.edges, edgeSelection]);
  const version = definition?.versions.at(-1)?.number;

  const library = (
    <aside className="kw-library" aria-label="Steps you can add">
      <h2>Add a step</h2>
      {(['Triggers', 'Engineering', 'Control flow', 'Data'] as const).map((category) => <div key={category} className="kw-category">
        <h3>{category}</h3>
        {catalog.filter((item) => item.category === category).map((item) => (
          <button className="kw-library-node" key={item.type} disabled={busy || graph.nodes.length >= 24}
            draggable={!busy} onDragStart={(event) => event.dataTransfer.setData('application/kepler-node', item.type)}
            onClick={() => addNode(item)}><Plus size={14} />{item.label}</button>
        ))}
      </div>)}
    </aside>
  );
  const inspector = tab === 'Editor' ? selected && spec && (
    <aside className="kw-inspector" aria-label="The selected step">
      <h2>This step</h2>
      {selected && spec ? <>
        <strong>{spec.label}</strong>
        <p>{spec.description}</p>
        <p>{spec.input === 'json-list' ? 'It takes data from several steps.' : spec.input ? 'It takes data from one step.' : 'It starts the workflow.'}</p>
        {spec.fields.map((field) => {
          const value = selected.config[field.key] ?? '';
          const isN8nBinding = spec.type === 'n8n-workflow' && field.key === 'binding';
          const options = isN8nBinding
            ? n8nBindings.map(({ key, label = key, testAvailable }) => ({ value: key, label: testAvailable ? label : `${label} (production only)` }))
            : field.options;
          const id = `kw-field-${field.key}`;
          const change = (next: string) => edit({
            ...graph, nodes: graph.nodes.map((node) => node.id === selected.id ? {
              ...node, config: { ...node.config, [field.key]: next },
            } : node),
          });
          return <div key={id}>
            <label htmlFor={id}>{field.label}{field.required ? ' (required)' : ''}</label>
            {options ? <select id={id} disabled={busy} required={field.required} value={value}
              onChange={(event) => change(event.target.value)}>
              <option value="">Choose an option</option>
              {isN8nBinding && value && !options.some((option) => option.value === value) &&
                <option value={value} disabled>{value} (unavailable)</option>}
              {options.map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}
            </select> : <input id={id} disabled={busy} maxLength={200} required={field.required} value={value}
              onChange={(event) => change(event.target.value)} />}
            {isN8nBinding && options?.length === 0 && <p>No n8n webhook has been authorized for this project.</p>}
          </div>;
        })}
        {spec.input && <div>
          <div className="kw-connect">
            {graph.edges.filter((edge) => edge.target === selected.id).map((edge) => (
              <button key={edge.source} className="cc-btn cc-btn-outline" disabled={busy} onClick={() =>
                edit({ ...graph, edges: graph.edges.filter((item) => item.source !== edge.source || item.target !== edge.target) })
              }>Disconnect {nodes.find((item) => item.id === edge.source)?.data.spec.label}</button>
            ))}
            {(spec.input === 'json-list' || !graph.edges.some((edge) => edge.target === selected.id)) && <>
              <label htmlFor="kw-input-node">Takes its data from</label>
              <select id="kw-input-node" value={sourceId} onChange={(event) => setSourceId(event.target.value)}>
                <option value="">Choose a step</option>
                {nodes.filter((node) => canConnect(graph, { source: node.id, target: selected.id })).map((node) => (
                  <option key={node.id} value={node.id}>{node.data.spec.label} · {node.id.slice(0, 4)}</option>
                ))}
              </select>
              <button className="cc-btn cc-btn-outline" disabled={busy || !sourceId} onClick={() => connect({ source: sourceId, target: selected.id })}>Connect</button>
            </>}
          </div>
        </div>}
        <button className="cc-btn cc-btn-ghost" disabled={busy} onClick={() => {
          edit({ nodes: graph.nodes.filter((node) => !selection.includes(node.id)), edges: graph.edges.filter((edge) => !selection.includes(edge.source) && !selection.includes(edge.target)) });
          setSelection([]);
        }}>{selection.length > 1 ? 'Remove these steps' : 'Remove this step'}</button>
      </> : null}
    </aside>
  ) : (
    <section className="kw-inspector">
      <h2>Selected execution</h2>
      {run ? <>
        <strong>{run.status}</strong>
        <p>{run.version === null ? 'Draft test' : `Published v${run.version}`}</p>
        <p>{new Date(run.startedAt).toLocaleString()}</p>
        <p>{run.events.length} recorded events</p>
      </> : null}
    </section>
  );
  return (
    <section className="kw-workspace" aria-label="Workflow workspace" aria-busy={busy}>
      <fieldset className="kw-command" disabled={busy || !ready}>
        <div>
          <label htmlFor="kw-project">Project</label>
          <select id="kw-project" disabled={busy} value={activeProject} onChange={(event) => {
            const nextProject = event.target.value;
            requestOpenWithDiscardGuard(() => {
              applyOpenWorkflow();
              setProjectId(nextProject);
            });
          }}>
            <option value="" disabled>Choose a project</option>
            {projects.map((project) => <option key={project.id} value={project.id}>{project.name}</option>)}
          </select>
        </div>
        <div>
          <label htmlFor="kw-open">Saved workflows</label>
          <select id="kw-open" value={definition?.id ?? ''} disabled={!activeProject} onChange={(event) => {
            const nextWf = workflows.find((item) => item.id === event.target.value);
            requestOpenWithDiscardGuard(() => applyOpenWorkflow(nextWf));
          }}>
            <option value="">New workflow</option>
            {workflows.filter((item) => item.projectId === activeProject).map((item) => <option value={item.id} key={item.id}>{item.name}</option>)}
          </select>
        </div>
        {n8nBindings.length > 0 && <div>
          <label htmlFor="kw-n8n-relay">Create from n8n</label>
          <select id="kw-n8n-relay" value="" onChange={(event) => openN8nRelay(event.target.value)}>
            <option value="">Choose a connected workflow</option>
            {n8nBindings.map(({ key, label }) => <option value={key} key={key}>{label ?? key}</option>)}
          </select>
        </div>}
        <div className="kw-name">
          <label htmlFor="kw-name">Workflow name</label>
          <input id="kw-name" value={name} maxLength={100} onChange={(event) => setName(event.target.value)} />
        </div>
        <span className="kw-version">{dirty ? 'Unsaved changes' : version ? `Published v${version}` : definition ? 'Draft saved' : 'New draft'}</span>
        <button className="cc-btn cc-btn-outline" disabled={!activeProject || !dirty} onClick={() => void perform(save)}>Save draft</button>
        <button className="cc-btn cc-btn-primary" disabled={!activeProject || !graph.nodes.length} onClick={() => void perform(async () => {
          const workflow = dirty || !definition ? await save() : definition;
          updateWorkflow((await api.publishWorkflow(workflow.id, workflow.revision)).workflow);
        })}>Publish</button>
      </fieldset>
      {n8nBindings.length > 0 && <form className="kw-test" onSubmit={(event) => {
        event.preventDefault();
        void perform(draftFromBrief);
      }}>
        <label htmlFor="kw-workflow-brief">Describe a draft using a connected n8n workflow</label>
        <input id="kw-workflow-brief" required minLength={3} maxLength={1500} value={proposalBrief}
          placeholder={`Run ${n8nBindings[0].key} every 30 minutes`}
          onChange={(event) => setProposalBrief(event.target.value)} />
        <button className="cc-btn cc-btn-outline" type="submit" disabled={busy}>Build proposal</button>
        {proposalTestAvailable !== undefined && <p role="status">
          {proposalTestAvailable ? 'Proposal ready for a draft test.' : 'Proposal ready. Configure the n8n test webhook to run a draft test.'}
        </p>}
      </form>}
      {n8nAuthoring && <form className="kw-test" aria-label="Create n8n workflow draft" onSubmit={(event) => {
        event.preventDefault();
        void perform(async () => {
          const { draft } = await api.createN8nDraft(activeProject, n8nDraftName.trim(), n8nGeneration ? n8nBrief.trim() || undefined : undefined);
          setN8nDrafts((drafts) => [draft, ...drafts]);
          setN8nSelectedDraftId(draft.id);
          setN8nDraftName('');
          setN8nBrief('');
        });
      }}>
        <label htmlFor="kw-n8n-name">New n8n webhook draft</label>
        <input id="kw-n8n-name" name="name" required minLength={3} maxLength={80}
          value={n8nDraftName} onChange={(event) => setN8nDraftName(event.target.value)} />
        {n8nGeneration && <>
          <label htmlFor="kw-n8n-brief">Workflow brief (optional)</label>
          <textarea id="kw-n8n-brief" name="brief" value={n8nBrief} minLength={3} maxLength={1500}
            onChange={(event) => setN8nBrief(event.target.value)} />
        </>}
        <button className="cc-btn cc-btn-outline" type="submit" disabled={busy}>
          {n8nGeneration && n8nBrief.trim() ? 'Generate inactive draft' : 'Create inactive draft'}
        </button>
      </form>}
      {n8nAuthoring && selectedN8nDraft && <section className="kw-test" aria-label="n8n draft review">
        <label htmlFor="kw-n8n-review">Review n8n draft</label>
        <select id="kw-n8n-review" value={selectedN8nDraft.id} disabled={busy}
          onChange={(event) => {
            setN8nSelectedDraftId(event.target.value);
            setN8nExecutionId('');
          }}>
          {n8nDrafts.map((draft) => <option value={draft.id} key={draft.id}>{draft.name}</option>)}
        </select>
        <p><a href={selectedN8nDraft.editorUrl} target="_blank" rel="noreferrer">Open in n8n</a></p>
        {!selectedN8nDraft.publishedAt && <div>
          <label htmlFor="kw-n8n-sample">Sample webhook body (JSON)</label>
          <textarea id="kw-n8n-sample" maxLength={8000} value={n8nSample} onChange={(event) => setN8nSample(event.target.value)} />
          <button type="button" className="cc-btn cc-btn-outline" disabled={busy} onClick={() => void perform(async () => {
            const { executionId } = await api.runN8nDraftSample(activeProject, selectedN8nDraft.id, n8nSample);
            setN8nExecutionId(executionId);
          })}>Run draft sample</button>
        </div>}
        {selectedN8nDraft.publishedAt ? <p role="status">Published · {selectedN8nDraft.test?.versionId}</p> :
          <form onSubmit={(event) => {
            event.preventDefault();
            void perform(async () => {
              const { draft } = await api.verifyN8nDraft(activeProject, selectedN8nDraft.id, n8nExecutionId.trim());
              setN8nDrafts((drafts) => drafts.map((entry) => entry.id === draft.id ? draft : entry));
            });
          }}>
            <label htmlFor="kw-n8n-execution">Successful execution ID from n8n</label>
            <input id="kw-n8n-execution" required maxLength={128} value={n8nExecutionId}
              onChange={(event) => setN8nExecutionId(event.target.value)} />
            <button type="submit" className="cc-btn cc-btn-outline" disabled={busy}>Verify test</button>
            {selectedN8nDraft.test && <>
              <p role="status">Test {selectedN8nDraft.test.executionId} verified · Version {selectedN8nDraft.test.versionId}</p>
              <button type="button" className="cc-btn cc-btn-primary" disabled={busy} onClick={() => {
                const versionId = selectedN8nDraft.test?.versionId;
                const draftId = selectedN8nDraft.id;
                if (!versionId) return;
                setPendingConfirm({
                  title: 'Publish n8n Draft Version',
                  description: `Approve and publish tested n8n version ${versionId} to production?`,
                  confirmLabel: 'Publish Version',
                  action: () =>
                    perform(async () => {
                      const { draft } = await api.publishN8nDraft(activeProject, draftId, versionId);
                      setN8nDrafts((drafts) => drafts.map((entry) => entry.id === draft.id ? draft : entry));
                      const { bindings } = await api.listN8nBindings(activeProject);
                      setN8nBindings(bindings);
                    }),
                });
              }}>Approve and publish tested version</button>
            </>}
          </form>}
      </section>}
      {problem && <ErrorStateCard message={problem} onRetry={() => setProblem('')} retryLabel="Dismiss" />}
      {!activeProject ? (
        <EmptyStateCard
          icon={<FolderOpen size={22} />}
          title="Choose a project to build a workflow"
          description="Create or select a project from Projects to compose, test, and schedule workflow graphs."
        />
      ) : (
        <>
          <div className="kw-tools">
            <div className="kw-tabs" aria-label="Workflow views">
              {(['Editor', 'Executions', 'Test'] as const).map((item) => <button key={item} type="button" aria-pressed={tab === item} onClick={() => setTab(item)}>{item}</button>)}
            </div>
            {tab === 'Editor' && <div className="kw-tools-actions">
              <button className="cc-btn cc-btn-ghost" title="Undo" aria-label="Undo" disabled={!past.length || busy} onClick={undo}><Undo2 size={16} /></button>
              <button className="cc-btn cc-btn-ghost" title="Redo" aria-label="Redo" disabled={!future.length || busy} onClick={redo}><Redo2 size={16} /></button>
              <button className="cc-btn cc-btn-ghost" disabled={!graph.nodes.length || busy} onClick={arrange}>Arrange</button>
              <button className="cc-btn cc-btn-ghost" aria-pressed={grid} onClick={() => setGrid(!grid)}>Grid</button>
              <button className="cc-btn cc-btn-ghost" disabled={busy || !graph.nodes.length} onClick={() => void perform(async () => {
                const { nodeCount } = await api.validateWorkflow({ projectId: activeProject, graph });
                setValidation({ graph, message: `${nodeCount} ${nodeCount === 1 ? 'node ready' : 'nodes ready'} to run` });
              })}>Validate</button>
              <span role="status" className="kw-version">{validation?.graph === graph ? validation.message : ''}</span>
            </div>}
          </div>
          {tab === 'Editor' && <div className="kw-editor">
            {library}
            <div className="kw-canvas" onKeyDown={(event) => {
              if ((!event.ctrlKey && !event.metaKey) || event.altKey || busy) return;
              const key = event.key.toLowerCase();
              if (key === 'z') {
                event.preventDefault();
                if (event.shiftKey) redo(); else undo();
              }
              if (key === 'c' && selection.length) {
                event.preventDefault();
                clipboard.current = {
                  nodes: graph.nodes.filter((node) => selection.includes(node.id)),
                  edges: graph.edges.filter((edge) => selection.includes(edge.source) && selection.includes(edge.target)),
                };
              }
              const copied = clipboard.current;
              if (key === 'v' && copied && graph.nodes.length + copied.nodes.length <= 24) {
                event.preventDefault();
                const ids = new Map(copied.nodes.map((node) => [node.id, crypto.randomUUID()]));
                const additions = copied.nodes.map((node) => ({
                  ...node, id: ids.get(node.id)!, position: { x: node.position.x + 32, y: node.position.y + 32 },
                }));
                edit({
                  nodes: [...graph.nodes, ...additions],
                  edges: [...graph.edges, ...copied.edges.map((edge) => ({ source: ids.get(edge.source)!, target: ids.get(edge.target)! }))],
                });
                setSelection(additions.map((node) => node.id));
              }
            }} onDragOver={(event) => event.preventDefault()} onDrop={(event) => {
              event.preventDefault();
              const item = catalog.find((entry) => entry.type === event.dataTransfer.getData('application/kepler-node'));
              if (item && !busy) addNode(item, flow.current?.screenToFlowPosition({ x: event.clientX, y: event.clientY }));
            }}>
              {!graph.nodes.length && <div className="kw-canvas-empty"><GitFork size={28} /><p>Choose a step to start. A workflow begins with a trigger.</p></div>}
              <ReactFlow nodes={nodes} edges={edges} nodeTypes={nodeTypes} defaultEdgeOptions={edgeDefaults} onInit={(instance) => { flow.current = instance; }}
                fitView fitViewOptions={FIT} minZoom={0.25} maxZoom={2} snapToGrid={grid} snapGrid={[16, 16]}
                nodesDraggable={!busy} nodesConnectable={!busy} edgesReconnectable={false}
                isValidConnection={(connection) => canConnect(graph, connection)} onConnect={connect}
                onNodeDragStart={() => { moveStart.current = graph; }}
                onNodeDragStop={() => {
                  if (!moveStart.current) return;
                  const previous = moveStart.current;
                  moveStart.current = null;
                  setPast((items) => [...items.slice(-39), previous]);
                  setFuture([]);
                }}
                deleteKeyCode={busy ? null : ['Backspace', 'Delete']}
                onDelete={({ nodes: removedNodes, edges: removedEdges }) => {
                  const removed = new Set(removedNodes.map((node) => node.id));
                  const links = new Set(removedEdges.map((edge) => edge.id));
                  edit({
                    nodes: graph.nodes.filter((node) => !removed.has(node.id)),
                    edges: graph.edges.filter((edge) => !links.has(edgeId(edge)) && !removed.has(edge.source) && !removed.has(edge.target)),
                  });
                  setSelection((current) => current.filter((id) => !removed.has(id)));
                  setEdgeSelection((current) => current.filter((id) => !links.has(id)));
                }}
                onNodesChange={(changes) => {
                  setSelection((current) => {
                    const next = new Set(current);
                    for (const change of changes) if (change.type === 'select') {
                      if (change.selected) next.add(change.id); else next.delete(change.id);
                    }
                    return next.size === current.length && current.every((id) => next.has(id)) ? current : [...next];
                  });
                  const positions = [...changes].flatMap((change) => change.type === 'position' && change.position ? [[change.id, change.position] as const] : []);
                  if (positions.length) {
                    const byId = new Map(positions);
                    const next = { ...graph, nodes: graph.nodes.map((node) => ({ ...node, position: byId.get(node.id) ?? node.position })) };
                    if (moveStart.current) setGraph(next); else edit(next);
                  }
                }}
                onEdgesChange={(changes) => {
                  setEdgeSelection((current) => {
                    const next = new Set(current);
                    for (const change of changes) if (change.type === 'select') {
                      if (change.selected) next.add(change.id); else next.delete(change.id);
                    }
                    return next.size === current.length && current.every((id) => next.has(id)) ? current : [...next];
                  });
                }}>
                {grid && <Background gap={20} size={1} />}
                <Controls showInteractive={false} />
                {nodes.length > 0 && <MiniMap pannable zoomable />}
              </ReactFlow>
            </div>
            {inspector}
          </div>}
          {tab !== 'Editor' && run && inspector}
          {tab === 'Test' && <div className="kw-test">
            <h2>Manual execution</h2>
            <label htmlFor="kw-run-input">Trigger input (JSON)</label>
            <textarea id="kw-run-input" maxLength={8000} value={input} onChange={(event) => setInput(event.target.value)} />
            {availableMissions.length > 0 && <>
              <label htmlFor="kw-run-mission">Attach published run to Herdr mission</label>
              <select id="kw-run-mission" value={targetMission?.id ?? ''} disabled={busy}
                onChange={(event) => setTargetMissionId(event.target.value)}>
                <option value="">No mission</option>
                {availableMissions.map((mission) => <option key={mission.id} value={mission.id}>
                  {mission.title} · {mission.paneId}
                </option>)}
              </select>
            </>}
            <div className="kw-tools-actions">
              <button className="cc-btn cc-btn-primary" disabled={busy || !graph.nodes.length} onClick={() => void perform(() => execute('test'))}><FlaskConical size={15} />{dirty ? 'Save and test draft' : 'Test draft'}</button>
              <button className="cc-btn cc-btn-outline" disabled={busy || !version} onClick={() => void perform(() => execute('published'))}><Play size={15} />Run published{version ? ` v${version}` : ''}</button>
            </div>
            {definition && version && availableMissions.length > 0 && <div className="kw-tools-actions">
              <button className="cc-btn cc-btn-outline" disabled={busy || !targetMission ||
                missionGrants.some((grant) => grant.missionId === targetMission.id)}
                onClick={() => targetMission && void perform(async () => {
                  const { grant } = await api.grantMissionWorkflow(definition.id, targetMission.id);
                  setMissionGrants((items) => [...items.filter((item) => item.id !== grant.id), grant]);
                })}>Let the linked agent run v{version} once</button>
              {missionGrants.map((grant) => <button key={grant.id} className="cc-btn cc-btn-outline" disabled={busy}
                onClick={() => ask(removal('Revoke', `the grant to ${grant.paneId}`, 'That agent can no longer run this workflow.'), () => void perform(async () => {
                  await api.revokeMissionWorkflow(definition.id, grant.id);
                  setMissionGrants((items) => items.filter((item) => item.id !== grant.id));
                }))}>Revoke grant to {grant.paneId}</button>)}
            </div>}
            {definition && version && <form onSubmit={(event) => {
              event.preventDefault();
              void perform(startSchedule);
            }}>
              <h2>Scheduled execution</h2>
              {definition.schedule && <p role="status">
                Version {definition.schedule.version} every {definition.schedule.intervalMinutes} min.
                Next run {new Date(definition.schedule.nextAt).toLocaleString()}.
              </p>}
              <label htmlFor="kw-schedule-interval">Interval in minutes</label>
              <input id="kw-schedule-interval" name="intervalMinutes" type="number" min={1} max={10080}
                required disabled={busy} value={scheduleMinutes} onChange={(event) => setScheduleMinutes(event.target.value)} />
              <div className="kw-tools-actions">
                <button className="cc-btn cc-btn-outline" type="submit" disabled={busy}>Schedule v{version} with the JSON above</button>
                {definition.schedule && <button className="cc-btn cc-btn-outline" type="button" disabled={busy}
                  onClick={() => ask(removal('Stop', `the schedule of ${definition.name}`, 'It no longer runs by itself. The workflow stays.'), () => void perform(stopSchedule))}>Disable schedule</button>}
              </div>
            </form>}
          </div>}
          {tab === 'Executions' && <div className="kw-history">
            <h2>Execution history</h2>
            {!runs.length && <p>No executions for this workflow yet.</p>}
            {runs.map((item) => <button className="cc-btn cc-btn-outline" key={item.id} aria-pressed={run?.id === item.id} onClick={() => setRun(item)}>
              {new Date(item.startedAt).toLocaleString()} · {item.version === null ? 'Draft test' : `v${item.version}`} · {item.trigger ?? 'manual'} · {item.status}
            </button>)}
          </div>}
          <div className="kw-operation-panels">
          <section className="kw-collaboration" aria-labelledby="kw-brain-title">
            <header>
              <h2 id="kw-brain-title">Brain collaboration</h2>
              <button className="cc-btn cc-btn-ghost" onClick={() => onBrain(activeProject, brainSession?.id)}>Open Brain</button>
            </header>
            <div className="kw-brain-messages" aria-live="polite">
              {brainSession?.messages.filter((message) => message.role === 'brain').slice(-2).map((message) => (
                <p key={message.id}>{message.content}</p>
              ))}
            </div>
            <form onSubmit={(event) => {
              event.preventDefault();
              if (brainPrompt.trim()) void perform(askBrain);
            }}>
              <label htmlFor="kw-brain-prompt">What should Brain review?</label>
              <div className="kw-prompt">
                <input id="kw-brain-prompt" required disabled={busy} maxLength={1000} value={brainPrompt} onChange={(event) => setBrainPrompt(event.target.value)} />
                <button className="cc-btn cc-btn-outline" disabled={busy || !brainPrompt.trim()} type="submit">Ask Brain</button>
              </div>
            </form>
          </section>
          <div className="kw-console">
            <header><h2>Execution log</h2>{run && <span aria-live="polite">{run.status} · {run.id.slice(0, 8)}</span>}
              {run?.status === 'running' && <button className="cc-btn cc-btn-outline" disabled={busy} onClick={() =>
                void perform(async () => { setRun((await api.cancelWorkflowRun(run.workflowId, run.id)).run); })
              }>Cancel run</button>}
              {run?.missionDelivery && <span>Herdr acknowledged on {run.missionDelivery.paneId}</span>}
              {run?.missionSessionId && run.status === 'succeeded' && !run.missionDelivery &&
                <button className="cc-btn cc-btn-outline" disabled={busy} onClick={() =>
                  void perform(async () => {
                    const { run: delivered } = await api.deliverWorkflowRun(run.workflowId, run.id);
                    setRun(delivered);
                    setRuns((items) => items.map((item) => item.id === delivered.id ? delivered : item));
                  })
                }>Send output to linked mission</button>}
              {run && run.version !== null && ['failed', 'interrupted', 'cancelled'].includes(run.status) &&
                <button className="cc-btn cc-btn-outline" disabled={busy} onClick={() =>
                  void perform(async () => {
                    setRun((await api.retryWorkflowRun(run.workflowId, run.id, crypto.randomUUID(), run.status === 'interrupted')).run);
                  })
                }>{run.status === 'interrupted' ? 'Resume' : 'Retry published'} v{run.version}</button>}
            </header>
            {run ? run.events.map((event) => <details key={event.id}>
              <summary>{new Date(event.at).toLocaleTimeString()} · {event.label} · {event.status}</summary>
              {event.output !== undefined && <pre>{JSON.stringify(event.output, null, 2)}</pre>}
              {event.error && <p>{event.error}</p>}
            </details>) : <p>Test a draft or select an execution to inspect its events.</p>}
          </div>
          </div>
        </>
      )}

      <ConfirmDialog
        open={Boolean(pendingConfirm)}
        title={pendingConfirm?.title ?? ''}
        description={pendingConfirm?.description ?? ''}
        confirmLabel={pendingConfirm?.confirmLabel ?? 'Confirm'}
        tone={pendingConfirm?.tone ?? 'primary'}
        busy={busy}
        onCancel={() => setPendingConfirm(null)}
        onConfirm={async () => {
          const target = pendingConfirm;
          setPendingConfirm(null);
          if (target) await target.action();
        }}
      />
      {question}
    </section>
  );
}
