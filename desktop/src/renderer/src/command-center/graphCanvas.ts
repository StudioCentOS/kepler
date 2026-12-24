import {
  createSimulation,
  fitView,
  isSettled,
  labelAlpha,
  lerpView,
  neighbourhood,
  nodeAt,
  positionsOf,
  rankByDegree,
  reheat,
  settle,
  tick,
  toWorld,
  zoomAt,
  type GraphData,
  type Simulation,
  type View,
} from "./forceGraph";
import { labelLines, placeLabel, type Box } from "./graphLabels";

// The drawing and the gestures of the knowledge graph on a 2D canvas. React owns the controls
// around it; this class owns the frame loop, so a pointer move never re-renders a component.

export type PointerKind = "mouse" | "touch" | "pen";

export type GraphCanvasEvents = {
  /** Mouse over a node, or -1 when it leaves. */
  onHover: (index: number) => void;
  /** A tap or click without a drag: a node index, or -1 on empty space. */
  onTap: (index: number, pointer: PointerKind) => void;
  /** Escape on the focused canvas. */
  onEscape: () => void;
};

export type GraphCanvasOptions = {
  /** The color of each kind of node: a CSS color, or a custom property as `--name` or `--name,fallback`. */
  colors: (kind: string) => string;
  /** Compact widget inside a page: the wheel and one finger scroll the page, not the graph. */
  compact: boolean;
  /** Optional resting label cap so dense graphs stay crisp and readable. */
  maxLabels?: number;
  /** Optional count of highest-degree hubs that keep subtle readable labels even at overview fit zoom. */
  alwaysLabelTopHubs?: number;
};

type Palette = { kinds: Map<string, string>; edge: string; text: string; muted: string; halo: string; font: string };

type Gesture =
  | { kind: "idle" }
  | { kind: "press"; id: number; node: number; sx: number; sy: number; pointer: PointerKind }
  | { kind: "drag-node"; id: number; node: number }
  | { kind: "pan"; id: number; lx: number; ly: number }
  | { kind: "pinch"; dist: number; mx: number; my: number; view: View };

type Tween = { from: View; to: View; start: number; ms: number };

const TAP_SLOP = { mouse: 4, pen: 6, touch: 10 } as const;
const HIT_SLOP_PX = { mouse: 4, pen: 6, touch: 14 } as const;
const DOUBLE_TAP_MS = 320;
const VIEW_MS = 320;
const FADE_MS = 140;
const APPEAR_MS = 450;
const WARM_MS = 120;
const MAX_LABELS = 48;
const LABEL_PX = 12;
const LINE_PX = 15;
/** The longest line of the note in focus, in characters: it shows its whole title. */
const FOCUS_LINE = 44;
const LABEL_PAD_X = 6;
const LABEL_PAD_Y = 4;
const DIM_ALPHA = 0.14;
const EDGE_ALPHA = 0.30;

const easeOut = (t: number) => 1 - Math.pow(1 - t, 3);

function pointerKind(e: PointerEvent): PointerKind {
  return e.pointerType === "touch" ? "touch" : e.pointerType === "pen" ? "pen" : "mouse";
}

export class GraphCanvas {
  private readonly canvas: HTMLCanvasElement;
  private readonly ctx: CanvasRenderingContext2D;
  private readonly events: GraphCanvasEvents;
  private readonly compact: boolean;
  private readonly maxLabels: number;
  private readonly alwaysLabelTopHubs: number;
  private readonly reducedQuery: MediaQueryList;
  private readonly themeQuery: MediaQueryList;
  private readonly resizeObserver: ResizeObserver;
  private readonly themeObserver: MutationObserver;
  private readonly visibilityObserver: IntersectionObserver;
  private dprQuery: MediaQueryList | null = null;

  private graph: GraphData = { nodes: [], links: [], adjacency: [] };
  private sim: Simulation = createSimulation(this.graph);
  private ranked: number[] = [];
  private kindBuckets = new Map<string, number[]>();
  private readonly colors: (kind: string) => string;
  private view: View = { k: 1, x: 0, y: 0 };
  private width = 0;
  private height = 0;
  private dpr = 1;
  private palette: Palette | null = null;
  private labelWidths = new Map<string, number>();

  private focus = -1;
  private matches: ReadonlySet<number> | null = null;
  private active: ReadonlySet<number> | null = null;
  private fade = 0;
  private fadeOn = false;
  private fadeFrom = 0;
  private fadeStart = 0;
  private appearStart = 0;
  private tween: Tween | null = null;
  // The view follows the layout as it opens until the person moves it themselves.
  private autoFit = true;

  private gesture: Gesture = { kind: "idle" };
  private readonly pointers = new Map<number, { x: number; y: number }>();
  private lastTap = { at: 0, x: 0, y: 0 };
  private hover = -1;
  private raf = 0;
  private visible = true;
  private destroyed = false;

  constructor(canvas: HTMLCanvasElement, events: GraphCanvasEvents, options: GraphCanvasOptions) {
    const ctx = canvas.getContext("2d", { alpha: true });
    if (!ctx) throw new Error("canvas 2d context unavailable");
    this.canvas = canvas;
    this.ctx = ctx;
    this.events = events;
    this.compact = options.compact;
    this.colors = options.colors;
    this.maxLabels = options.maxLabels ?? (options.compact ? 22 : MAX_LABELS);
    this.alwaysLabelTopHubs = options.alwaysLabelTopHubs ?? 0;
    this.reducedQuery = matchMedia("(prefers-reduced-motion: reduce)");
    this.themeQuery = matchMedia("(prefers-color-scheme: dark)");

    canvas.addEventListener("pointerdown", this.onPointerDown);
    canvas.addEventListener("pointermove", this.onPointerMove);
    canvas.addEventListener("pointerup", this.onPointerUp);
    canvas.addEventListener("pointercancel", this.onPointerCancel);
    canvas.addEventListener("pointerleave", this.onPointerLeave);
    // Not passive: in the full view the wheel zooms the graph instead of scrolling the page.
    canvas.addEventListener("wheel", this.onWheel, { passive: false });
    canvas.addEventListener("keydown", this.onKeyDown);
    this.themeQuery.addEventListener("change", this.onTheme);
    this.reducedQuery.addEventListener("change", this.onReducedChange);

    this.themeObserver = new MutationObserver(this.onTheme);
    this.themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "data-kp-theme", "data-cc-theme", "class", "style"] });
    this.resizeObserver = new ResizeObserver(() => this.resize());
    this.resizeObserver.observe(canvas);
    // A graph scrolled out of view stops its frame loop (rAF already stops in a hidden tab).
    this.visibilityObserver = new IntersectionObserver((entries) => {
      this.visible = entries.some((entry) => entry.isIntersecting);
      if (this.visible) this.requestFrame();
    });
    this.visibilityObserver.observe(canvas);
    this.watchDpr();
    this.resize();
  }

  destroy(): void {
    this.destroyed = true;
    cancelAnimationFrame(this.raf);
    const c = this.canvas;
    c.removeEventListener("pointerdown", this.onPointerDown);
    c.removeEventListener("pointermove", this.onPointerMove);
    c.removeEventListener("pointerup", this.onPointerUp);
    c.removeEventListener("pointercancel", this.onPointerCancel);
    c.removeEventListener("pointerleave", this.onPointerLeave);
    c.removeEventListener("wheel", this.onWheel);
    c.removeEventListener("keydown", this.onKeyDown);
    this.themeQuery.removeEventListener("change", this.onTheme);
    this.reducedQuery.removeEventListener("change", this.onReducedChange);
    this.dprQuery?.removeEventListener("change", this.onDprChange);
    this.themeObserver.disconnect();
    this.resizeObserver.disconnect();
    this.visibilityObserver.disconnect();
  }

  private get reduced(): boolean {
    return this.reducedQuery.matches;
  }

  /** A new set of nodes: the ones already drawn keep their place, the layout warms up again. */
  setGraph(graph: GraphData): void {
    const first = this.graph.nodes.length === 0;
    const previous = first ? undefined : positionsOf(this.graph, this.sim);
    this.graph = graph;
    this.sim = createSimulation(graph, previous);
    this.ranked = rankByDegree(graph);
    this.kindBuckets = new Map();
    graph.nodes.forEach((node, idx) => this.kindBuckets.set(node.kind, [...(this.kindBuckets.get(node.kind) ?? []), idx]));
    this.palette = null;
    this.gesture = { kind: "idle" };
    this.pointers.clear();
    this.focus = -1;
    this.hover = -1;
    this.active = null;
    this.fade = 0;
    this.fadeOn = false;
    if (this.reduced) {
      settle(this.sim);
      if (first || this.autoFit) this.view = this.fitTarget();
    } else {
      if (first) {
        // Most of the layout happens before the first picture: it opens as a map and not as a full disc.
        const start = performance.now();
        while (!isSettled(this.sim) && performance.now() - start < WARM_MS) tick(this.sim);
        this.appearStart = performance.now();
        this.view = this.fitTarget();
      }
      this.autoFit = this.autoFit || first;
    }
    this.requestFrame();
  }

  /** The node in focus (hover, tap or keyboard) lights with its neighbours; a search lights its matches. */
  setHighlight(focus: number, matches: ReadonlySet<number> | null): void {
    this.focus = focus >= 0 && focus < this.graph.nodes.length ? focus : -1;
    this.matches = matches;
    const next = this.focus >= 0 ? neighbourhood(this.graph, this.focus) : matches;
    // When the highlight goes away the last lit set stays until the fade-out ends.
    if (next !== null) this.active = next;
    const on = next !== null;
    if (on !== this.fadeOn) {
      this.fadeFrom = this.fade;
      this.fadeStart = performance.now();
      this.fadeOn = on;
    }
    if (this.reduced) {
      this.fade = on ? 1 : 0;
      if (!on) this.active = null;
    }
    this.requestFrame();
  }

  zoomBy(factor: number): void {
    this.autoFit = false;
    this.animateTo(zoomAt(this.view, this.width / 2, this.height / 2, factor));
  }

  fit(): void {
    this.autoFit = false;
    this.animateTo(this.fitTarget());
  }

  centerOn(index: number): void {
    if (index < 0 || index >= this.sim.n) return;
    this.autoFit = false;
    const k = Math.max(this.view.k, 1.6);
    this.animateTo({ k, x: this.width / 2 - this.sim.x[index] * k, y: this.height / 2 - this.sim.y[index] * k });
  }

  panBy(dx: number, dy: number): void {
    this.autoFit = false;
    this.animateTo({ ...this.view, x: this.view.x + dx, y: this.view.y + dy });
  }

  private fitTarget(): View {
    const pad = Math.min(48, Math.max(16, Math.min(this.width, this.height) * 0.08));
    return fitView(this.sim, Math.max(1, this.width), Math.max(1, this.height), pad, undefined, this.compact ? 1.4 : 2);
  }

  private animateTo(target: View): void {
    if (this.reduced) {
      this.tween = null;
      this.view = target;
    } else {
      this.tween = { from: this.view, to: target, start: performance.now(), ms: VIEW_MS };
    }
    this.requestFrame();
  }

  private requestFrame(): void {
    if (this.destroyed || this.raf !== 0 || !this.visible) return;
    this.raf = requestAnimationFrame(this.frame);
  }

  private readonly frame = (now: number): void => {
    this.raf = 0;
    let again = false;
    if (this.reduced) {
      if (!isSettled(this.sim)) settle(this.sim);
      this.autoFit = false;
      this.tween = null;
      this.fade = this.fadeOn ? 1 : 0;
      if (this.fade === 0 && !this.fadeOn) this.active = null;
      this.draw(now);
      return;
    }
    if (!isSettled(this.sim)) {
      tick(this.sim);
      again = true;
      if (this.autoFit && !this.tween) {
        const target = this.fitTarget();
        this.view = lerpView(this.view, target, 0.12, this.width / 2, this.height / 2);
      }
    }
    if (isSettled(this.sim)) this.autoFit = false;
    if (this.tween) {
      const t = Math.min(1, (now - this.tween.start) / this.tween.ms);
      this.view = lerpView(this.tween.from, this.tween.to, easeOut(t), this.width / 2, this.height / 2);
      if (t >= 1) this.tween = null;
      else again = true;
    }
    const target = this.fadeOn ? 1 : 0;
    if (this.fade !== target) {
      const t = Math.min(1, (now - this.fadeStart) / FADE_MS);
      this.fade = this.fadeFrom + (target - this.fadeFrom) * t;
      if (t >= 1) this.fade = target;
      else again = true;
    }
    if (this.fade === 0 && !this.fadeOn) this.active = null;
    if (now - this.appearStart < APPEAR_MS) again = true;
    this.draw(now);
    if (again) this.requestFrame();
  };

  // Theme and size.

  private readonly onTheme = (): void => {
    this.palette = null;
    this.labelWidths.clear();
    this.requestFrame();
  };

  private readonly onReducedChange = (): void => {
    if (this.reduced) {
      settle(this.sim);
      if (this.autoFit) this.view = this.fitTarget();
      this.autoFit = false;
      this.appearStart = 0;
      this.tween = null;
      this.fade = this.fadeOn ? 1 : 0;
      if (this.raf !== 0) {
        cancelAnimationFrame(this.raf);
        this.raf = 0;
      }
    }
    this.requestFrame();
  };

  private readonly onDprChange = (): void => {
    this.watchDpr();
    this.resize();
  };

  private watchDpr(): void {
    this.dprQuery?.removeEventListener("change", this.onDprChange);
    this.dprQuery = matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
    this.dprQuery.addEventListener("change", this.onDprChange);
  }

  private resize(): void {
    const rect = this.canvas.getBoundingClientRect();
    const w = Math.max(1, Math.round(rect.width));
    const h = Math.max(1, Math.round(rect.height));
    const dpr = Math.min(3, Math.max(1, window.devicePixelRatio || 1));
    if (w === this.width && h === this.height && dpr === this.dpr) return;
    // Keep the centre of the picture where it was when the box changes size.
    if (this.width > 0 && this.height > 0) {
      this.view = { ...this.view, x: this.view.x + (w - this.width) / 2, y: this.view.y + (h - this.height) / 2 };
    }
    this.width = w;
    this.height = h;
    this.dpr = dpr;
    this.canvas.width = Math.round(w * dpr);
    this.canvas.height = Math.round(h * dpr);
    if (this.autoFit) this.view = this.fitTarget();
    this.requestFrame();
  }

  private readPalette(): Palette {
    const style = getComputedStyle(this.canvas);
    const token = (name: string) => style.getPropertyValue(name).trim();
    const resolve = (color: string) => {
      const [name = "", otherwise = ""] = color.split(",");
      return color.startsWith("--") ? token(name) || otherwise : color;
    };
    return {
      kinds: new Map([...this.kindBuckets.keys()].map((kind) => [kind, resolve(this.colors(kind))])),
      edge: token("--cc-text-3"),
      text: token("--cc-text"),
      muted: token("--cc-text-3"),
      halo: token("--cc-bg"),
      font: style.fontFamily,
    };
  }

  // Drawing.

  private draw(now: number): void {
    const palette = (this.palette ??= this.readPalette());
    const { ctx, sim, graph, dpr } = this;
    const { k, x: ox, y: oy } = this.view;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, this.canvas.width, this.canvas.height);
    if (sim.n === 0) return;

    const appear = this.reduced ? 1 : easeOut(Math.min(1, (now - this.appearStart) / APPEAR_MS));
    const active = this.active;
    const fade = active ? this.fade : 0;
    const dimmed = 1 - (1 - DIM_ALPHA) * fade;
    const margin = 40 / k;
    const [wx0, wy0] = toWorld(this.view, 0, 0);
    const [wx1, wy1] = toWorld(this.view, this.width, this.height);
    const inView = (i: number) => sim.x[i] >= wx0 - margin && sim.x[i] <= wx1 + margin && sim.y[i] >= wy0 - margin && sim.y[i] <= wy1 + margin;

    ctx.setTransform(dpr * k, 0, 0, dpr * k, dpr * ox, dpr * oy);
    ctx.lineCap = "round";

    // Links: one path for all, then the focused node's links on top in its own colour.
    ctx.globalAlpha = EDGE_ALPHA * appear * (active ? 1 - 0.75 * fade : 1);
    ctx.strokeStyle = palette.edge;
    ctx.lineWidth = 1 / k;
    ctx.beginPath();
    for (let l = 0; l < sim.linkSource.length; l++) {
      const s = sim.linkSource[l];
      const t = sim.linkTarget[l];
      if (!inView(s) && !inView(t)) continue;
      ctx.moveTo(sim.x[s], sim.y[s]);
      ctx.lineTo(sim.x[t], sim.y[t]);
    }
    ctx.stroke();

    const focusNode = this.focus >= 0 ? graph.nodes[this.focus] : undefined;
    if (focusNode && fade > 0) {
      ctx.globalAlpha = 0.9 * fade * appear;
      ctx.strokeStyle = palette.kinds.get(focusNode.kind)!;
      ctx.lineWidth = 1.6 / k;
      ctx.beginPath();
      for (const nb of graph.adjacency[this.focus] ?? []) {
        ctx.moveTo(sim.x[this.focus], sim.y[this.focus]);
        ctx.lineTo(sim.x[nb], sim.y[nb]);
      }
      ctx.stroke();
    }

    // Nodes: pre-bucketed by kind so 2,000 discs render in one fast pass per kind.
    const minR = 1.6 / k;
    for (const [kind, bucket] of this.kindBuckets) {
      if (bucket.length === 0) continue;
      ctx.fillStyle = palette.kinds.get(kind)!;
      for (const lit of [false, true]) {
        if (lit && !active) continue;
        ctx.globalAlpha = (lit ? 1 : active ? dimmed : 1) * appear;
        ctx.beginPath();
        for (let idx = 0; idx < bucket.length; idx++) {
          const i = bucket[idx] as number;
          if (!inView(i)) continue;
          if (active && active.has(i) !== lit) continue;
          const r = Math.max(minR, sim.radius[i]);
          ctx.moveTo(sim.x[i] + r, sim.y[i]);
          ctx.arc(sim.x[i], sim.y[i], r, 0, Math.PI * 2);
        }
        ctx.fill();
      }
    }

    // Rings mark the node in focus, its direct neighbours, and search matches.
    const ring = (i: number, offsetPx: number) => {
      const rr = Math.max(minR, sim.radius[i]) + offsetPx / k;
      ctx.moveTo(sim.x[i] + rr, sim.y[i]);
      ctx.arc(sim.x[i], sim.y[i], rr, 0, Math.PI * 2);
    };
    ctx.globalAlpha = appear;
    if (this.matches && this.matches.size > 0 && this.focus < 0) {
      ctx.strokeStyle = palette.text;
      ctx.lineWidth = 1.5 / k;
      ctx.beginPath();
      for (const i of this.matches) if (inView(i)) ring(i, 2.5);
      ctx.stroke();
    }
    if (this.focus >= 0 && fade > 0) {
      const neighbours = graph.adjacency[this.focus] ?? [];
      if (neighbours.length > 0) {
        ctx.globalAlpha = 0.72 * fade * appear;
        ctx.strokeStyle = focusNode ? palette.kinds.get(focusNode.kind)! : palette.text;
        ctx.lineWidth = 1.3 / k;
        ctx.beginPath();
        for (const nb of neighbours) if (inView(nb)) ring(nb, 2.2);
        ctx.stroke();
      }
      ctx.globalAlpha = appear;
      ctx.strokeStyle = palette.text;
      ctx.lineWidth = 2.2 / k;
      ctx.beginPath();
      ring(this.focus, 3);
      ctx.stroke();
    }

    this.drawLabels(palette, appear, fade, inView);
    ctx.globalAlpha = 1;
  }

  private measure(label: string): number {
    let w = this.labelWidths.get(label);
    if (w === undefined) {
      w = this.ctx.measureText(label).width;
      this.labelWidths.set(label, w);
    }
    return w;
  }

  private drawLabels(palette: Palette, appear: number, fade: number, inView: (i: number) => boolean): void {
    const { ctx, sim, graph, dpr } = this;
    const { k, x: ox, y: oy } = this.view;
    const active = this.active;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.font = `500 ${LABEL_PX}px ${palette.font}`;
    ctx.textAlign = "center";
    ctx.textBaseline = "top";
    ctx.lineJoin = "round";
    ctx.lineWidth = 3.5;
    ctx.strokeStyle = palette.halo;

    // The focused node first, then the lit ones, then by links: a crowded spot keeps the important name.
    const order: number[] = [];
    if (this.focus >= 0) order.push(this.focus);
    if (active) for (const i of this.ranked) if (active.has(i) && i !== this.focus) order.push(i);
    for (const i of this.ranked) if (!(active?.has(i) ?? false)) order.push(i);

    const seen = Array.from({ length: sim.n }, (_, i) => i).filter(inView);
    const slot = new Map(seen.map((i, at) => [i, at]));
    const dots = seen.map((i) => ({ x: sim.x[i] * k + ox, y: sim.y[i] * k + oy, r: sim.radius[i] * k }));
    const boxes: Box[] = [];
    const labelLimit = active && fade > 0.2 ? Math.max(this.maxLabels, 36) : this.maxLabels;
    const topHubs = this.alwaysLabelTopHubs > 0 ? new Set(this.ranked.slice(0, this.alwaysLabelTopHubs)) : null;
    let drawn = 0;
    for (const i of order) {
      if (drawn >= labelLimit) break;
      if (!inView(i)) continue;
      const lit = active?.has(i) ?? false;
      const byZoom = Math.max(labelAlpha(sim.radius[i], k), topHubs?.has(i) ? 0.88 : 0);
      // Lit names always show; the others follow the zoom and fade out while something is in focus.
      const alpha = (lit && fade > 0 ? Math.max(byZoom, fade) : byZoom * (1 - 0.85 * fade)) * appear;
      if (alpha < 0.06) continue;
      // A resting name is kept short so many fit; the note in focus shows its whole title.
      const full = graph.nodes[i]?.label ?? "";
      const lines = i === this.focus ? labelLines(full, FOCUS_LINE) : labelLines(full);
      const w = Math.max(...lines.map((line) => this.measure(line))) + 2 * LABEL_PAD_X;
      const h = lines.length * LINE_PX + LABEL_PAD_Y;
      const own = slot.get(i)!;
      // The note in focus is always named, even on top of a dot.
      const box =
        placeLabel(own, dots, boxes, w, h, this.width) ??
        // The notes everything points at are named even over small dots, never over another name.
        (i === this.focus ? placeLabel(0, [dots[own]!], [], w, h, this.width) : topHubs?.has(i) ? placeLabel(0, [dots[own]!], boxes, w, h, this.width) : null);
      if (!box) continue;
      boxes.push(box);
      drawn += 1;
      ctx.globalAlpha = alpha;
      ctx.fillStyle = lit || fade === 0 ? palette.text : palette.muted;
      const cx = (box.x0 + box.x1) / 2;
      lines.forEach((line, row) => ctx.strokeText(line, cx, box.y0 + row * LINE_PX));
      lines.forEach((line, row) => ctx.fillText(line, cx, box.y0 + row * LINE_PX));
    }
  }

  // Gestures.

  private local(e: PointerEvent | WheelEvent): [number, number] {
    const rect = this.canvas.getBoundingClientRect();
    return [e.clientX - rect.left, e.clientY - rect.top];
  }

  private hit(sx: number, sy: number, pointer: PointerKind): number {
    const [wx, wy] = toWorld(this.view, sx, sy);
    return nodeAt(this.sim, wx, wy, HIT_SLOP_PX[pointer] / this.view.k);
  }

  private release(): void {
    if (this.gesture.kind === "drag-node") {
      const i = this.gesture.node;
      this.sim.fx[i] = Number.NaN;
      this.sim.fy[i] = Number.NaN;
      this.sim.alphaTarget = 0;
      if (this.reduced) settle(this.sim);
    }
    this.gesture = { kind: "idle" };
    this.canvas.style.cursor = "";
  }

  private readonly onPointerDown = (e: PointerEvent): void => {
    const pointer = pointerKind(e);
    if (e.button !== 0 && pointer === "mouse") return;
    const [sx, sy] = this.local(e);
    // In the compact widget a finger scrolls the page; only a tap reaches the graph.
    this.pointers.set(e.pointerId, { x: sx, y: sy });
    if (this.pointers.size === 2 && !this.compact) {
      this.release();
      const [a, b] = [...this.pointers.values()];
      if (a && b) {
        this.gesture = { kind: "pinch", dist: Math.hypot(a.x - b.x, a.y - b.y) || 1, mx: (a.x + b.x) / 2, my: (a.y + b.y) / 2, view: this.view };
        this.autoFit = false;
        this.tween = null;
      }
      return;
    }
    if (this.pointers.size > 1) return;
    if (!(this.compact && pointer === "touch")) this.canvas.setPointerCapture(e.pointerId);
    this.gesture = { kind: "press", id: e.pointerId, node: this.hit(sx, sy, pointer), sx, sy, pointer };
  };

  private readonly onPointerMove = (e: PointerEvent): void => {
    const pointer = pointerKind(e);
    const [sx, sy] = this.local(e);
    if (this.pointers.has(e.pointerId)) this.pointers.set(e.pointerId, { x: sx, y: sy });
    const g = this.gesture;

    if (g.kind === "idle") {
      if (pointer === "touch") return;
      const i = this.hit(sx, sy, pointer);
      this.canvas.style.cursor = i >= 0 ? "pointer" : "grab";
      if (i !== this.hover) {
        this.hover = i;
        this.events.onHover(i);
      }
      return;
    }
    if (g.kind === "pinch") {
      const [a, b] = [...this.pointers.values()];
      if (!a || !b) return;
      const dist = Math.hypot(a.x - b.x, a.y - b.y) || 1;
      const mx = (a.x + b.x) / 2;
      const my = (a.y + b.y) / 2;
      const zoomed = zoomAt(g.view, g.mx, g.my, dist / g.dist);
      this.view = { ...zoomed, x: zoomed.x + (mx - g.mx), y: zoomed.y + (my - g.my) };
      this.requestFrame();
      return;
    }
    if (g.id !== e.pointerId) return;
    if (g.kind === "press") {
      if (Math.hypot(sx - g.sx, sy - g.sy) < TAP_SLOP[g.pointer]) return;
      if (this.compact && g.pointer === "touch") {
        this.gesture = { kind: "idle" };
        return;
      }
      this.autoFit = false;
      this.tween = null;
      if (g.node >= 0) {
        this.gesture = { kind: "drag-node", id: g.id, node: g.node };
        this.sim.alphaTarget = 0.25;
        reheat(this.sim, 0.25);
      } else {
        this.gesture = { kind: "pan", id: g.id, lx: sx, ly: sy };
        this.canvas.style.cursor = "grabbing";
      }
    }
    const now = this.gesture;
    if (now.kind === "drag-node") {
      const [wx, wy] = toWorld(this.view, sx, sy);
      this.sim.fx[now.node] = wx;
      this.sim.fy[now.node] = wy;
      this.requestFrame();
    } else if (now.kind === "pan") {
      this.view = { ...this.view, x: this.view.x + sx - now.lx, y: this.view.y + sy - now.ly };
      this.gesture = { ...now, lx: sx, ly: sy };
      this.requestFrame();
    }
  };

  private readonly onPointerUp = (e: PointerEvent): void => {
    this.pointers.delete(e.pointerId);
    const g = this.gesture;
    if (g.kind === "pinch") {
      // Lifting one finger of a pinch ends it; the other finger does not start a pan by surprise.
      if (this.pointers.size === 0) this.gesture = { kind: "idle" };
      return;
    }
    if (g.kind === "press" && g.id === e.pointerId) {
      this.gesture = { kind: "idle" };
      this.tap(g.node, g.sx, g.sy, g.pointer);
      return;
    }
    if ((g.kind === "drag-node" || g.kind === "pan") && g.id === e.pointerId) this.release();
  };

  private tap(node: number, sx: number, sy: number, pointer: PointerKind): void {
    const now = performance.now();
    const double = now - this.lastTap.at < DOUBLE_TAP_MS && Math.hypot(sx - this.lastTap.x, sy - this.lastTap.y) < 30;
    this.lastTap = double ? { at: 0, x: 0, y: 0 } : { at: now, x: sx, y: sy };
    if (double) {
      // Double tap centres on a node, or brings the whole graph back on empty space.
      if (node >= 0) this.centerOn(node);
      else this.fit();
      return;
    }
    this.events.onTap(node, pointer);
  }

  private readonly onPointerCancel = (e: PointerEvent): void => {
    this.pointers.delete(e.pointerId);
    this.release();
  };

  private readonly onPointerLeave = (e: PointerEvent): void => {
    if (pointerKind(e) === "touch" || this.gesture.kind !== "idle") return;
    if (this.hover !== -1) {
      this.hover = -1;
      this.events.onHover(-1);
    }
  };

  private readonly onWheel = (e: WheelEvent): void => {
    // The compact widget lets the page scroll; a trackpad pinch (ctrl) still zooms it.
    if (this.compact && !e.ctrlKey && !e.metaKey) return;
    e.preventDefault();
    const [sx, sy] = this.local(e);
    const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? this.height : 1;
    const factor = Math.exp(-e.deltaY * unit * (e.ctrlKey ? 0.01 : 0.0015));
    this.autoFit = false;
    this.tween = null;
    this.view = zoomAt(this.view, sx, sy, factor);
    this.requestFrame();
  };

  private readonly onKeyDown = (e: KeyboardEvent): void => {
    const step = 60;
    const actions: Record<string, () => void> = {
      "+": () => this.zoomBy(1.3),
      "=": () => this.zoomBy(1.3),
      "-": () => this.zoomBy(1 / 1.3),
      "0": () => this.fit(),
      ArrowLeft: () => this.panBy(step, 0),
      ArrowRight: () => this.panBy(-step, 0),
      ArrowUp: () => this.panBy(0, step),
      ArrowDown: () => this.panBy(0, -step),
      Escape: () => this.events.onEscape(),
    };
    const action = actions[e.key];
    if (!action) return;
    e.preventDefault();
    action();
  };
}
