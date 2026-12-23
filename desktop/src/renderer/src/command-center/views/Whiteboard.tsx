// The whiteboard of a project: an endless canvas of blocks, sections, words, pen lines and arrows.
import { useCallback, useEffect, useMemo, useRef, useState, type DragEvent, type PointerEvent, type ReactElement } from 'react';
import {
  Background,
  BackgroundVariant,
  ConnectionMode,
  Controls,
  MarkerType,
  MiniMap,
  Position,
  ReactFlow,
  ReactFlowProvider,
  ViewportPortal,
  useReactFlow,
  useViewport,
  type Edge,
  type EdgeChange,
  type NodeChange,
} from '@xyflow/react';
import {
  AlignCenterHorizontal,
  AlignCenterVertical,
  AlignEndHorizontal,
  AlignEndVertical,
  AlignHorizontalSpaceBetween,
  AlignStartHorizontal,
  AlignStartVertical,
  AlignVerticalSpaceBetween,
  BringToFront,
  Circle,
  Columns3,
  Copy,
  Diamond,
  Download,
  Frame,
  Grid3x3,
  ImagePlus,
  Map as MapIcon,
  MessageCircle,
  MousePointer2,
  Pencil,
  Redo2,
  SendToBack,
  Square,
  StickyNote,
  Table2,
  Trash2,
  Type,
  Undo2,
  Upload,
} from 'lucide-react';
import '@xyflow/react/dist/style.css';
import './whiteboard.css';
import type { Task } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { BOARD_COLORS, EMPTY_TABLE, FIRST_PAGE, SIZES, firstSection, nextId, onPage, pagesOf, strokeFrom, without, type BoardColor, type BoardElement } from '../boardModel';
import { align, distribute, duplicate, fromJson, nudge, reorder, toJson, type AlignMode } from '../boardEdit';
import { exportPage, shrink } from '../boardFiles';
import { placeCards } from '../boardCards';
import { useBoard } from '../useBoard';
import { usePresence } from '../usePresence';
import { EditingContext, NODE_TYPES, type BoardNode, type Editing } from '../components/BoardNodes';
import { BoardPages, peerColor } from '../components/BoardPages';

type Tool = 'select' | 'note' | 'box' | 'ellipse' | 'diamond' | 'section' | 'text' | 'table' | 'comment' | 'pen';
const TOOLS: ReadonlyArray<{ id: Tool; label: string; key: string; Icon: typeof Square }> = [
  { id: 'select', label: 'Select', key: 'v', Icon: MousePointer2 },
  { id: 'note', label: 'Sticky note', key: 'n', Icon: StickyNote },
  { id: 'box', label: 'Box', key: 'r', Icon: Square },
  { id: 'ellipse', label: 'Ellipse', key: 'o', Icon: Circle },
  { id: 'diamond', label: 'Diamond', key: 'd', Icon: Diamond },
  { id: 'section', label: 'Section', key: 's', Icon: Frame },
  { id: 'text', label: 'Text', key: 't', Icon: Type },
  { id: 'table', label: 'Table', key: 'g', Icon: Table2 },
  { id: 'comment', label: 'Comment', key: 'c', Icon: MessageCircle },
  { id: 'pen', label: 'Pen', key: 'p', Icon: Pencil },
];

const ALIGNS: ReadonlyArray<{ mode: AlignMode; label: string; Icon: typeof Square }> = [
  { mode: 'left', label: 'Align left', Icon: AlignStartVertical },
  { mode: 'centerX', label: 'Align centres across', Icon: AlignCenterVertical },
  { mode: 'right', label: 'Align right', Icon: AlignEndVertical },
  { mode: 'top', label: 'Align top', Icon: AlignStartHorizontal },
  { mode: 'centerY', label: 'Align centres down', Icon: AlignCenterHorizontal },
  { mode: 'bottom', label: 'Align bottom', Icon: AlignEndHorizontal },
];

/** The side of each block that faces the other, so an arrow takes the short way. */
function sides(a: BoardElement, b: BoardElement): { sourceHandle: Position; targetHandle: Position } {
  const dx = b.x + b.w / 2 - (a.x + a.w / 2);
  const dy = b.y + b.h / 2 - (a.y + a.h / 2);
  if (Math.abs(dx) > Math.abs(dy)) {
    return dx > 0 ? { sourceHandle: Position.Right, targetHandle: Position.Left } : { sourceHandle: Position.Left, targetHandle: Position.Right };
  }
  return dy > 0 ? { sourceHandle: Position.Bottom, targetHandle: Position.Top } : { sourceHandle: Position.Top, targetHandle: Position.Bottom };
}

function Canvas({ projectId, tasks }: { projectId: string; tasks: readonly Task[] }): ReactElement {
  const { elements, setElements, ready, error, remember, undo, redo, catchUp } = useBoard(projectId);
  const [tag] = useState(() => Math.random().toString(36).slice(2, 7));
  const [openPage, setOpenPage] = useState(FIRST_PAGE);
  const [me, setMe] = useState('');
  const [problem, setProblem] = useState('');
  const picker = useRef<HTMLInputElement>(null);
  const jsonPicker = useRef<HTMLInputElement>(null);
  const [snap, setSnap] = useState(false);
  const [overview, setOverview] = useState(false);
  const pages = useMemo(() => pagesOf(elements), [elements]);
  // A page removed in another window sends this one back to the first.
  const page = pages.some((p) => p.id === openPage) ? openPage : FIRST_PAGE;
  const { peers, pointer } = usePresence(projectId, page, me, catchUp);
  const { zoom } = useViewport();
  const here = useMemo(() => onPage(elements, page), [elements, page]);
  const [tool, setTool] = useState<Tool>('select');
  const [color, setColor] = useState<BoardColor | ''>('');
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set());
  const [editingId, setEditingId] = useState('');
  const [ink, setInk] = useState<Array<{ x: number; y: number }>>([]);
  const pen = useRef<Array<{ x: number; y: number }>>([]);
  const flow = useReactFlow();
  const fitted = useRef('');

  // Pages sit over the top edge and the toolbar over the bottom one.
  const fit = useCallback((): void => {
    const phone = window.innerWidth < 768;
    const only = phone ? firstSection(here) : [];
    void flow.fitView({
      padding: phone ? { top: '64px', left: '56px', right: '16px', bottom: '130px' } : { top: '64px', left: '56px', right: '24px', bottom: '88px' },
      maxZoom: phone ? 1.4 : 1,
      ...(only.length > 0 && { nodes: only.map((id) => ({ id })) }),
    });
  }, [flow, here]);

  useEffect(() => {
    if (!ready || fitted.current === page || !here.length) return;
    fitted.current = page;
    requestAnimationFrame(() => fit());
  }, [ready, page, here.length, fit]);

  useEffect(() => {
    api.getMe().then(({ user }) => setMe(user.name)).catch(() => undefined);
  }, []);

  const tagged = (all: BoardElement[]): string => nextId(all, `-${tag}`)();
  const where = page === FIRST_PAGE ? {} : { page };

  const change = (id: string, patch: Partial<BoardElement>): void =>
    setElements((all) => all.map((el) => (el.id === id ? { ...el, ...patch } : el)));
  const add = (make: (id: string) => BoardElement, under = false): void => {
    remember();
    setElements((all) => (under ? [make(tagged(all)), ...all] : [...all, make(tagged(all))]));
  };
  const remove = (ids: ReadonlySet<string>): void => {
    if (!ids.size) return;
    remember();
    setElements((all) => without(all, ids));
    setSelected(new Set());
  };

  const nodes = useMemo(
    (): BoardNode[] =>
      here
        .filter((el) => el.type !== 'arrow')
        .map((el) => ({
          id: el.id,
          type: 'element',
          position: { x: el.x, y: el.y },
          width: el.w,
          height: el.h,
          measured: { width: el.w, height: el.h },
          zIndex: el.type === 'section' ? -1 : el.type === 'comment' ? 10 : 0,
          selected: selected.has(el.id),
          data: { el },
        })),
    [here, selected],
  );
  const edges = useMemo((): Edge[] => {
    const byId = new Map(here.map((el) => [el.id, el]));
    return here.flatMap((el) => {
      const from = el.type === 'arrow' ? byId.get(el.from!) : undefined;
      const to = el.type === 'arrow' ? byId.get(el.to!) : undefined;
      if (!from || !to) return [];
      return [{ id: el.id, source: from.id, target: to.id, ...sides(from, to), type: 'smoothstep', label: el.text || undefined, selected: selected.has(el.id), markerEnd: { type: MarkerType.ArrowClosed } }];
    });
  }, [here, selected]);

  const select = (id: string, on: boolean): void =>
    setSelected((all) => {
      const next = new Set(all);
      if (on) next.add(id);
      else next.delete(id);
      return next;
    });
  const onNodesChange = (changes: Iterable<NodeChange<BoardNode>>): void => {
    const gone = new Set<string>();
    for (const c of changes) {
      if (c.type === 'position' && c.position) change(c.id, { x: Math.round(c.position.x), y: Math.round(c.position.y) });
      else if (c.type === 'select') select(c.id, c.selected);
      else if (c.type === 'remove') gone.add(c.id);
    }
    remove(gone);
  };
  const onEdgesChange = (changes: Iterable<EdgeChange>): void => {
    const gone = new Set<string>();
    for (const c of changes) {
      if (c.type === 'select') select(c.id, c.selected);
      else if (c.type === 'remove') gone.add(c.id);
    }
    remove(gone);
  };

  const place = (at: { x: number; y: number }): void => {
    if (tool === 'select' || tool === 'pen') return;
    const size = tool === 'comment' ? { w: 36, h: 36 } : SIZES[tool];
    const plain = tool === 'section' || tool === 'text' || tool === 'table' || tool === 'comment' ? tool : null;
    const id = tagged(elements);
    remember();
    const el: BoardElement = {
      id,
      type: plain ?? 'shape',
      ...(plain ? {} : { kind: tool as BoardElement['kind'] }),
      ...(tool === 'table' ? { rows: EMPTY_TABLE() } : {}),
      ...(tool === 'comment' ? { by: me } : {}),
      ...where,
      x: Math.round(at.x - size.w / 2),
      y: Math.round(at.y - size.h / 2),
      ...size,
      text: tool === 'section' ? 'Section' : '',
      color: color || (tool === 'note' ? 'yellow' : plain ? 'gray' : 'blue'),
    };
    setElements((all) => (tool === 'section' ? [el, ...all] : [...all, el]));
    setEditingId(id);
    if (tool === 'comment') setSelected(new Set([id]));
    setTool('select');
  };

  /** Puts pictures where they were dropped, or in the middle of what is in view. */
  const insert = async (files: Iterable<File>, at?: { x: number; y: number }): Promise<void> => {
    setProblem('');
    let offset = 0;
    for (const file of files) {
      if (!file.type.startsWith('image/')) continue;
      try {
        const picture = await shrink(file);
        const box = document.querySelector('.kp-wb')!.getBoundingClientRect();
        const centre = at ?? flow.screenToFlowPosition({ x: box.x + box.width / 2, y: box.y + box.height / 2 });
        const spot = { x: Math.round(centre.x - picture.w / 2 + offset), y: Math.round(centre.y - picture.h / 2 + offset) };
        add((id) => ({ id, type: 'image', ...where, ...spot, ...picture, text: file.name.slice(0, 200), color: 'gray' }));
        offset += 24;
      } catch {
        setProblem(`${file.name} is not a picture this browser can read.`);
      }
    }
  };
  const inserting = useRef(insert);
  inserting.current = insert;
  const bringing = useRef<(text: string) => boolean>(() => false);
  useEffect(() => {
    const paste = (e: ClipboardEvent): void => {
      if ((e.target as HTMLElement).closest?.('input, textarea')) return;
      const files = [...(e.clipboardData?.files ?? [])];
      if (files.length) void inserting.current(files);
      else if (bringing.current(e.clipboardData?.getData('text/plain') ?? '')) e.preventDefault();
    };
    document.addEventListener('paste', paste);
    return () => document.removeEventListener('paste', paste);
  }, []);
  const drop = (e: DragEvent): void => {
    e.preventDefault();
    void insert([...e.dataTransfer.files], flow.screenToFlowPosition({ x: e.clientX, y: e.clientY }));
  };

  const movableSelected = useMemo(() => elements.filter((el) => selected.has(el.id) && el.type !== 'arrow' && el.type !== 'page' && el.type !== 'reply'), [elements, selected]);
  const edit = (change_: (all: BoardElement[]) => BoardElement[]): void => {
    remember();
    setElements(change_);
  };
  /** The project's cards as notes under one section per status; a second run only refreshes them. */
  const bringInCards = (): void => {
    edit((all) => placeCards(all, tasks, page));
    requestAnimationFrame(() => fit());
  };
  const duplicateSelected = (): void => {
    if (!movableSelected.length) return;
    remember();
    const made = duplicate(elements, selected, `-${tag}`);
    setElements(made.elements);
    setSelected(new Set(made.added));
  };
  const selectAll = (): void => setSelected(new Set(here.map((el) => el.id)));
  const jsonOfSelection = (): string =>
    toJson(
      elements.filter((el) => selected.has(el.id) || (el.type === 'arrow' && selected.has(el.from!) && selected.has(el.to!))),
      page,
    );
  const bringIn = (text: string): boolean => {
    const made = fromJson(text, elements, page, `-${tag}`);
    if (!made) return false;
    remember();
    setElements(made.elements);
    setSelected(new Set(made.added));
    return true;
  };
  bringing.current = bringIn;
  const downloadJson = (): void => {
    const name = pages.find((p) => p.id === page)?.name ?? 'whiteboard';
    const link = document.createElement('a');
    link.href = URL.createObjectURL(new Blob([toJson(elements, page)], { type: 'application/json' }));
    link.download = `${name}.kepler.json`;
    link.click();
    URL.revokeObjectURL(link.href);
  };
  const readJsonFile = async (file: File): Promise<void> => {
    setProblem('');
    if (!bringIn(await file.text())) setProblem(`${file.name} is not a Kepler whiteboard file.`);
  };
  // Copy puts the selection on the system clipboard as the same JSON, so it pastes into another window.
  useEffect(() => {
    const copy = (e: ClipboardEvent): void => {
      if ((e.target as HTMLElement).closest?.('input, textarea') || !movableSelected.length) return;
      e.clipboardData?.setData('text/plain', jsonOfSelection());
      e.preventDefault();
    };
    document.addEventListener('copy', copy);
    return () => document.removeEventListener('copy', copy);
  }); // eslint-disable-line react-hooks/exhaustive-deps

  const paint = (next: BoardColor): void => {
    setColor(next);
    if (!selected.size) return;
    remember();
    setElements((all) => all.map((el) => (selected.has(el.id) ? { ...el, color: next } : el)));
  };

  const at = (e: PointerEvent): { x: number; y: number } => flow.screenToFlowPosition({ x: e.clientX, y: e.clientY });
  const penUp = (): void => {
    const stroke = strokeFrom(pen.current, tagged(elements), color || 'gray');
    pen.current = [];
    setInk([]);
    if (!stroke) return;
    remember();
    setElements((all) => [...all, { ...stroke, ...where }]);
  };

  const editing: Editing = {
    id: editingId,
    start: (id) => {
      if (id) remember();
      // A comment left empty is no comment.
      else setElements((all) => (all.some((el) => el.id === editingId && el.type === 'comment' && !el.text.trim()) ? without(all, new Set([editingId])) : all));
      setEditingId(id);
    },
    change,
    resize: (id, box) => change(id, { x: Math.round(box.x), y: Math.round(box.y), w: Math.round(box.width), h: Math.round(box.height) }),
    remember,
    replies: (commentId) => elements.filter((el) => el.type === 'reply' && el.from === commentId),
    reply: (commentId, text) => add((id) => ({ id, type: 'reply', from: commentId, by: me, text, x: 0, y: 0, w: 0, h: 0, color: 'gray' })),
    resolve: (commentId) => remove(new Set([commentId])),
  };
  // Clicking away from a new comment closes it.
  useEffect(() => {
    if (editingId && !selected.has(editingId) && elements.some((el) => el.id === editingId && el.type === 'comment')) editing.start('');
  }, [selected]); // eslint-disable-line react-hooks/exhaustive-deps
  const arrow = selected.size === 1 ? elements.find((el) => el.type === 'arrow' && selected.has(el.id)) : undefined;

  return (
    <EditingContext.Provider value={editing}>
      <div
        className={`kp-wb is-${tool}`}
        role="application"
        aria-label="Whiteboard"
        tabIndex={0}
        onPointerMove={(e) => {
          pointer.current = flow.screenToFlowPosition({ x: e.clientX, y: e.clientY });
        }}
        onPointerLeave={() => {
          pointer.current = null;
        }}
        onDragOver={(e) => e.preventDefault()}
        onDrop={drop}
        onKeyDown={(e) => {
          if ((e.target as HTMLElement).closest('input, textarea')) return;
          const mod = e.ctrlKey || e.metaKey;
          const key = e.key.toLowerCase();
          if (mod && key === 'z') {
            e.preventDefault();
            if (e.shiftKey) redo();
            else undo();
          } else if (mod && key === 'y') {
            e.preventDefault();
            redo();
          } else if (mod && key === 'd') {
            e.preventDefault();
            duplicateSelected();
          } else if (mod && key === 'a') {
            e.preventDefault();
            selectAll();
          } else if (!mod && !e.altKey && e.key.startsWith('Arrow') && movableSelected.length) {
            e.preventDefault();
            const step = e.shiftKey ? 10 : 1;
            const dx = e.key === 'ArrowLeft' ? -step : e.key === 'ArrowRight' ? step : 0;
            const dy = e.key === 'ArrowUp' ? -step : e.key === 'ArrowDown' ? step : 0;
            edit((all) => nudge(all, selected, dx, dy));
          } else if (!mod && !e.altKey && (e.key === ']' || e.key === '[') && selected.size) {
            edit((all) => reorder(all, selected, e.key === ']' ? 'front' : 'back'));
          } else if (!mod && !e.altKey) {
            const next = TOOLS.find((t) => t.key === e.key);
            if (next) setTool(next.id);
          }
        }}
      >
        <ReactFlow
          nodes={nodes}
          edges={edges}
          nodeTypes={NODE_TYPES}
          onNodesChange={onNodesChange}
          onEdgesChange={onEdgesChange}
          onNodeDragStart={remember}
          onConnect={({ source, target }) => {
            if (!source || !target || source === target) return;
            remember();
            setElements((all) => [...all, { id: tagged(all), type: 'arrow', ...where, from: source, to: target, x: 0, y: 0, w: 0, h: 0, text: '', color: 'gray' }]);
          }}
          onPaneClick={(e) => place(flow.screenToFlowPosition({ x: e.clientX, y: e.clientY }))}
          connectionMode={ConnectionMode.Loose}
          deleteKeyCode={['Backspace', 'Delete']}
          zoomOnDoubleClick={false}
          snapToGrid={snap}
          snapGrid={[20, 20]}
          minZoom={0.1}
          proOptions={{ hideAttribution: false }}
        >
          <Background variant={BackgroundVariant.Dots} gap={20} />
          <Controls showInteractive={false} position="top-left" />
          {overview && <MiniMap pannable zoomable position="bottom-right" ariaLabel="Map of the whiteboard" />}
          <ViewportPortal>
            {peers
              .filter((peer) => peer.page === page && peer.x !== null && peer.y !== null)
              .map((peer) => (
                <div key={peer.id} className="kp-wb-cursor" style={{ transform: `translate(${peer.x}px, ${peer.y}px) scale(${1 / zoom})`, color: peerColor(peer.id) }}>
                  <MousePointer2 size={18} fill="currentColor" aria-hidden="true" />
                  <span style={{ background: peerColor(peer.id) }}>{peer.name}</span>
                </div>
              ))}
          </ViewportPortal>
        </ReactFlow>

        <BoardPages
          pages={pages}
          page={page}
          peers={peers}
          onOpen={(id) => {
            setOpenPage(id);
            setSelected(new Set());
          }}
          onAdd={() => {
            const id = tagged(elements);
            remember();
            setElements((all) => [...all, { id, type: 'page', text: `Page ${pages.length + 1}`, x: 0, y: 0, w: 0, h: 0, color: 'gray' }]);
            setOpenPage(id);
            setSelected(new Set());
          }}
          onRename={(id, name) => {
            if (elements.some((el) => el.id === id)) {
              remember();
              change(id, { text: name });
            } else add(() => ({ id, type: 'page', text: name, x: 0, y: 0, w: 0, h: 0, color: 'gray' }));
          }}
          onRemove={(id) => remove(new Set([id]))}
          onExport={(kind) => {
            setProblem('');
            exportPage(elements, page, pages.find((p) => p.id === page)?.name ?? 'whiteboard', kind).catch((e: unknown) => setProblem(e instanceof Error ? e.message : 'The export failed.'));
          }}
        />

        {tool === 'pen' && (
          <svg
            className="kp-wb-pen"
            aria-label="Draw here"
            onPointerDown={(e) => {
              e.currentTarget.setPointerCapture(e.pointerId);
              pen.current = [at(e)];
            }}
            onPointerMove={(e) => {
              if (!pen.current.length) return;
              pen.current.push(at(e));
              const box = e.currentTarget.getBoundingClientRect();
              setInk((all) => [...all, { x: e.clientX - box.left, y: e.clientY - box.top }]);
            }}
            onPointerUp={penUp}
          >
            <polyline points={ink.map((p) => `${p.x},${p.y}`).join(' ')} />
          </svg>
        )}

        {movableSelected.length > 1 && (
          <div className="kp-wb-bar kp-wb-align" role="toolbar" aria-label="Align and space">
            {ALIGNS.map(({ mode, label, Icon }) => (
              <button key={mode} type="button" aria-label={label} title={label} onClick={() => edit((all) => align(all, selected, mode))}>
                <Icon size={16} aria-hidden="true" />
              </button>
            ))}
            <button type="button" aria-label="Space evenly across" title="Space evenly across" disabled={movableSelected.length < 3} onClick={() => edit((all) => distribute(all, selected, 'x'))}>
              <AlignHorizontalSpaceBetween size={16} aria-hidden="true" />
            </button>
            <button type="button" aria-label="Space evenly down" title="Space evenly down" disabled={movableSelected.length < 3} onClick={() => edit((all) => distribute(all, selected, 'y'))}>
              <AlignVerticalSpaceBetween size={16} aria-hidden="true" />
            </button>
          </div>
        )}

        <div className="kp-wb-bar" role="toolbar" aria-label="Drawing tools">
          {TOOLS.map(({ id, label, key, Icon }) => (
            <button key={id} type="button" aria-label={label} title={`${label} (${key.toUpperCase()})`} aria-pressed={tool === id} onClick={() => setTool(id)}>
              <Icon size={16} aria-hidden="true" />
            </button>
          ))}
          <button type="button" aria-label="Picture" title="Add a picture (or paste or drop one)" onClick={() => picker.current?.click()}>
            <ImagePlus size={16} aria-hidden="true" />
          </button>
          <input
            ref={picker}
            type="file"
            accept="image/png,image/jpeg,image/webp,image/gif"
            aria-label="Picture file"
            hidden
            multiple
            onChange={(e) => {
              void insert([...(e.target.files ?? [])]);
              e.target.value = '';
            }}
          />
          <span className="kp-wb-colors" role="group" aria-label="Color">
            {BOARD_COLORS.map((name) => (
              <button key={name} type="button" className={`is-${name}`} aria-label={name} aria-pressed={color === name} onClick={() => paint(name)} />
            ))}
          </span>
          {arrow && (
            <input className="cc-input" aria-label="Arrow label" placeholder="Arrow label" maxLength={200} value={arrow.text} onChange={(e) => change(arrow.id, { text: e.target.value })} />
          )}
          <button type="button" aria-label="Undo" title="Undo (Ctrl+Z)" onClick={undo}>
            <Undo2 size={16} aria-hidden="true" />
          </button>
          <button type="button" aria-label="Redo" title="Redo (Ctrl+Shift+Z)" onClick={redo}>
            <Redo2 size={16} aria-hidden="true" />
          </button>
          <span className="kp-wb-sep" role="separator" aria-hidden="true" />
          <button type="button" aria-label="Duplicate" title="Duplicate (Ctrl+D)" disabled={!movableSelected.length} onClick={duplicateSelected}>
            <Copy size={16} aria-hidden="true" />
          </button>
          <button type="button" aria-label="Bring to front" title="Bring to front (])" disabled={!selected.size} onClick={() => edit((all) => reorder(all, selected, 'front'))}>
            <BringToFront size={16} aria-hidden="true" />
          </button>
          <button type="button" aria-label="Send to back" title="Send to back ([)" disabled={!selected.size} onClick={() => edit((all) => reorder(all, selected, 'back'))}>
            <SendToBack size={16} aria-hidden="true" />
          </button>
          <span className="kp-wb-sep" role="separator" aria-hidden="true" />
          <button type="button" aria-label="Snap to grid" title="Snap to grid" aria-pressed={snap} onClick={() => setSnap((on) => !on)}>
            <Grid3x3 size={16} aria-hidden="true" />
          </button>
          <button type="button" aria-label="Bring in the cards" title="Bring in this project's cards, one section per status" disabled={!tasks.length} onClick={bringInCards}>
            <Columns3 size={16} aria-hidden="true" />
          </button>
          <button type="button" aria-label="Map" title="Show the map" aria-pressed={overview} onClick={() => setOverview((on) => !on)}>
            <MapIcon size={16} aria-hidden="true" />
          </button>
          <button type="button" aria-label="Export JSON" title="Save this page as a JSON file" onClick={downloadJson}>
            <Download size={16} aria-hidden="true" />
          </button>
          <button type="button" aria-label="Import JSON" title="Add a saved JSON page" onClick={() => jsonPicker.current?.click()}>
            <Upload size={16} aria-hidden="true" />
          </button>
          <input
            ref={jsonPicker}
            type="file"
            accept="application/json,.json"
            aria-label="Whiteboard file"
            hidden
            onChange={(e) => {
              const file = e.target.files?.[0];
              if (file) void readJsonFile(file);
              e.target.value = '';
            }}
          />
          <button type="button" aria-label="Delete" title="Delete" disabled={!selected.size} onClick={() => remove(selected)}>
            <Trash2 size={16} aria-hidden="true" />
          </button>
        </div>

        {ready && !here.length && !error && (
          <div className="kp-wb-empty">
            <p>An empty page. Draw with the tools below{tasks.length ? ', or lay out the cards of this project.' : '.'}</p>
            {tasks.length > 0 && (
              <button type="button" className="kp-hb-btn" onClick={bringInCards}>
                <Columns3 size={14} aria-hidden="true" /> Bring in the cards
              </button>
            )}
          </div>
        )}

        {(!ready || error || problem) && (
          <p className="kp-wb-state" role={error || problem ? 'alert' : 'status'}>
            {error || problem || 'Opening the whiteboard…'}
          </p>
        )}
      </div>
    </EditingContext.Provider>
  );
}

export function Whiteboard({ projectId, tasks = [] }: { projectId: string; tasks?: readonly Task[] }): ReactElement {
  // A new project is a new drawing, with its own history and view.
  return (
    <ReactFlowProvider key={projectId}>
      <Canvas projectId={projectId} tasks={tasks} />
    </ReactFlowProvider>
  );
}
