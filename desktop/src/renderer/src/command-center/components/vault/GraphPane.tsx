// The notes as dots and their links as lines, laid out by forces.
import { useEffect, useRef, useState, type ReactElement } from 'react';
import { Maximize, Minus, Plus } from 'lucide-react';
import { GraphCanvas } from '../../graphCanvas';
import type { GraphData } from '../../forceGraph';

/** A theme variable with its fallback, as the canvas reads it. */
export const VAULT_COLORS: Record<string, string> = { project: '--kp-project-2,#89b4fa', team: '--kp-project-3,#a6e3a1', agent: '--kp-project-1,#cba6f7', owner: '--kp-project-7,#f9e2af', missing: '#6c7086' };
export const cssColor = (color = ''): string => (color.startsWith('--') ? `var(${color})` : color);

export interface GraphGroup {
  id: string;
  label: string;
  count: number;
  color: string;
}

const PALETTE = ['#cba6f7', '#89b4fa', '#a6e3a1', '#fab387', '#f5c2e7', '#94e2d5', '#f9e2af', '#74c7ec'];

/** The groups of a graph, the largest first, each with its colour. A vault has the one it has in the list, a folder the
 * next that no vault uses. Past the palette they share a grey. */
export function graphGroups(ids: string[], label: (id: string) => string): GraphGroup[] {
  const counts = new Map<string, number>();
  for (const id of ids) counts.set(id, (counts.get(id) ?? 0) + 1);
  const vaults = Object.values(VAULT_COLORS);
  const free = PALETTE.map((color, i) => `--kp-project-${i + 1},${color}`).filter((color) => !vaults.includes(color));
  return [...counts]
    .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
    .map(([id, count]) => ({ id, label: label(id), count, color: (id.startsWith(':') && VAULT_COLORS[id.slice(1)]) || free.shift() || '--cc-text-3' }));
}

interface Props {
  graph: GraphData;
  groups: GraphGroup[];
  /** The note drawn in focus. */
  current?: string;
  query?: string;
  compact?: boolean;
  onOpen: (node: { id: string; label: string; kind: string }) => void;
}

export function GraphPane({ graph, groups, current, query = '', compact = false, onOpen }: Props): ReactElement {
  const element = useRef<HTMLCanvasElement>(null);
  const engine = useRef<GraphCanvas | null>(null);
  const shown = useRef(graph);
  const open = useRef(onOpen);
  const colors = useRef(new Map<string, string>());
  const [hover, setHover] = useState(-1);
  shown.current = graph;
  open.current = onOpen;
  colors.current = new Map(groups.map((group) => [group.id, group.color]));

  useEffect(() => {
    const canvas = new GraphCanvas(
      element.current!,
      {
        onHover: setHover,
        onTap: (index) => {
          const node = shown.current.nodes[index];
          if (node) open.current(node);
        },
        onEscape: () => setHover(-1),
      },
      { compact, alwaysLabelTopHubs: compact ? 0 : 24, colors: (kind) => colors.current.get(kind) ?? VAULT_COLORS.missing! },
    );
    engine.current = canvas;
    return () => canvas.destroy();
  }, [compact]);

  useEffect(() => {
    engine.current?.setGraph(graph);
    setHover(-1);
  }, [graph]);

  useEffect(() => {
    const needle = query.trim().toLowerCase();
    const matches = needle ? new Set(graph.nodes.flatMap((node, i) => (node.label.toLowerCase().includes(needle) ? [i] : []))) : null;
    const focus = hover >= 0 ? hover : graph.nodes.findIndex((node) => node.id === current);
    engine.current?.setHighlight(focus, matches);
  }, [graph, hover, query, current]);

  return (
    <div className={`kp-graph${compact ? ' is-compact' : ''}`}>
      <canvas ref={element} tabIndex={0} role="img" aria-label={`Graph of ${graph.nodes.length} notes and ${graph.links.length} links`} />
      {!compact && (
        <div className="kp-graph-zoom">
          <button type="button" aria-label="Zoom in" onClick={() => engine.current?.zoomBy(1.3)}>
            <Plus size={14} aria-hidden="true" />
          </button>
          <button type="button" aria-label="Zoom out" onClick={() => engine.current?.zoomBy(1 / 1.3)}>
            <Minus size={14} aria-hidden="true" />
          </button>
          <button type="button" aria-label="Fit" onClick={() => engine.current?.fit()}>
            <Maximize size={14} aria-hidden="true" />
          </button>
        </div>
      )}
    </div>
  );
}
