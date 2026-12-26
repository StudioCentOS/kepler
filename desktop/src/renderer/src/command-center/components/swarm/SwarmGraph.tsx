import { useEffect, useMemo, useRef, useState, type CSSProperties, type ReactElement } from 'react';
import { ChevronLeft, ChevronRight, Minus, Pause, Play, Plus, SkipBack } from 'lucide-react';
import type { RunStreamEvent } from '../../../../../shared/runActivity';
import { acceptedOrders, COORDINATOR, hive, orderLabel, swarmScene, type SwarmOrder, type SwarmRun, type SwarmScene, type SwarmTask } from '../../swarmScene';
import { SwarmFace } from './SwarmFace';

const SIDE = 84;
const GAP = 4;
const HEX = [[1, 0], [0.5, 0.866], [-0.5, 0.866], [-1, 0], [-0.5, -0.866], [0.5, -0.866]];
const hexagon = (x: number, y: number): string => HEX.map(([dx, dy]) => `${x + dx * (SIDE - GAP)},${y + dy * (SIDE - GAP)}`).join(' ');

/** "3m 40s" between two moments. */
export function spanLabel(from?: string, to?: string): string {
  const seconds = Math.max(0, Math.round((Date.parse(to ?? '') - Date.parse(from ?? '')) / 1000));
  if (Number.isNaN(seconds)) return '';
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  return hours > 0 ? `${hours}h ${minutes}m` : minutes > 0 ? `${minutes}m ${seconds % 60}s` : `${seconds}s`;
}

/** How long the playback stays on event `index`: the same for all, or as long as it really took. */
export function pause(events: RunStreamEvent[], index: number, real: boolean, speed: number): number {
  if (!real) return 700 / speed;
  const gap = Date.parse(events[index]?.created_at ?? '') - Date.parse(events[index - 1]?.created_at ?? '');
  // A minute of waiting is shown as three seconds: nobody watches a minute of nothing.
  return Math.min(3000, Math.max(120, Number.isNaN(gap) ? 700 : gap / 20)) / speed;
}

export function SwarmGraph({ run, live, tasks, events, onRead }: { run: SwarmRun; live: boolean; tasks: SwarmTask[]; events: RunStreamEvent[]; onRead: (name: string) => void }): ReactElement {
  /** How many events are shown; null follows the work live. */
  const [cursor, setCursor] = useState<number | null>(null);
  const [playing, setPlaying] = useState(false);
  const [view, setView] = useState<'hive' | 'mentions'>('hive');
  const [real, setReal] = useState(false);
  const [speed, setSpeed] = useState(1);
  const [zoom, setZoom] = useState(1);
  const at = cursor ?? events.length;
  const scene = useMemo(() => swarmScene(run, tasks, events, at), [run, tasks, events, at]);
  const go = (to: number): void => setCursor(to >= events.length ? null : Math.max(0, to));

  useEffect(() => {
    if (!playing) return;
    if (at >= events.length) { setPlaying(false); return; }
    const timer = setTimeout(() => setCursor(at + 1 >= events.length ? null : at + 1), pause(events, at, real, speed));
    return () => clearTimeout(timer);
  }, [playing, at, events, real, speed]);

  const play = (): void => {
    if (!playing && at >= events.length) setCursor(0);
    setPlaying(!playing);
  };

  return (
    <>
      <div className="kp-sw-time">
        <button type="button" onClick={() => { setPlaying(false); go(0); }} disabled={at === 0} aria-label="Back to the start"><SkipBack size={15} /></button>
        <button type="button" onClick={() => { setPlaying(false); go(at - 1); }} disabled={at === 0} aria-label="One step back"><ChevronLeft size={17} /></button>
        <button type="button" className="is-play" onClick={play} disabled={events.length === 0} aria-label={playing ? 'Pause' : 'Play what happened'}>{playing ? <Pause size={14} /> : <Play size={14} />}</button>
        <button type="button" onClick={() => { setPlaying(false); go(at + 1); }} disabled={cursor === null} aria-label="One step forward"><ChevronRight size={17} /></button>
        <input type="range" min={0} max={events.length} value={at} onChange={(event) => { setPlaying(false); go(Number(event.target.value)); }} aria-label="Moment of the work" />
        <button type="button" className={cursor === null ? 'is-now' : ''} onClick={() => { setPlaying(false); setCursor(null); }}><i className={`kp-sw-dot is-${cursor !== null ? 'waiting' : live ? 'live' : 'stopped'}`} />{live ? 'Live' : 'End'}</button>
      </div>
      <div className="kp-sw-controls">
        <span><b className="cc-num">{scene.posts.length} {scene.posts.length === 1 ? 'post' : 'posts'}</b> over {spanLabel(run.startedAt, events[Math.max(0, at - 1)]?.created_at) || '0s'}</span>
        <span className="kp-sw-switch" role="group" aria-label="View">
          <button type="button" aria-pressed={view === 'hive'} onClick={() => setView('hive')}>Hive</button>
          <button type="button" aria-pressed={view === 'mentions'} onClick={() => setView('mentions')}>Mentions</button>
        </span>
        <select value={real ? 'real' : 'even'} onChange={(event) => setReal(event.target.value === 'real')} aria-label="Pacing"><option value="even">Even pacing</option><option value="real">Real pacing</option></select>
        <select value={speed} onChange={(event) => setSpeed(Number(event.target.value))} aria-label="Speed">{[0.5, 1, 2, 4].map((value) => <option key={value} value={value}>{value}×</option>)}</select>
        <span className="kp-sw-zoom">
          <button type="button" onClick={() => setZoom(Math.max(0.6, zoom - 0.2))} disabled={zoom <= 0.6} aria-label="Smaller"><Minus size={14} /></button>
          <button type="button" onClick={() => setZoom(Math.min(2, zoom + 0.2))} disabled={zoom >= 2} aria-label="Larger"><Plus size={14} /></button>
        </span>
      </div>
      {view === 'hive' ? <Hive scene={scene} zoom={zoom} onRead={onRead} /> : <Mentions scene={scene} zoom={zoom} onRead={onRead} />}
      <p className="kp-sw-said" aria-live="off">{scene.posts.length > 0 ? <><b>@{scene.posts.at(-1)?.from}</b> {scene.posts.at(-1)?.text.replace(/[`*]/g, '').split('\n')[0]}</> : 'Nothing has happened yet.'}</p>
      <ul className="kp-sw-legend">
        {view === 'hive' ? <><li className="is-done">Done</li><li className="is-unproven">Not proven</li><li className="is-failed">Not accepted</li><li className="is-sent">Post just sent</li><li className="is-wait">Waiting on</li></> : <li>Thicker line, more posts</li>}
      </ul>
    </>
  );
}

/** Scales a drawing to the width it has. */
function Stage({ width, height, zoom, children }: { width: number; height: number; zoom: number; children: ReactElement | ReactElement[] }): ReactElement {
  const box = useRef<HTMLDivElement>(null);
  const [room, setRoom] = useState(0);
  useEffect(() => {
    const element = box.current;
    if (!element) return;
    const watch = new ResizeObserver(() => setRoom(element.clientWidth));
    watch.observe(element);
    return () => watch.disconnect();
  }, []);
  const scale = Math.min(1.35, (room || width) / width) * zoom;
  return (
    <div className="kp-sw-stage" ref={box}>
      <div style={{ width: width * scale, height: height * scale }}>
        <div className={scale < 0.85 ? 'kp-sw-draw is-small' : 'kp-sw-draw'} style={{ width, height, transform: `scale(${scale})`, '--sw-type': Math.min(1.35, Math.max(1, 1 / scale)) } as CSSProperties}>{children}</div>
      </div>
    </div>
  );
}

function Hive({ scene, zoom, onRead }: { scene: SwarmScene; zoom: number; onRead: (name: string) => void }): ReactElement {
  const cells = useMemo(() => hive(scene.orders.length), [scene.orders.length]);
  const points = [{ x: 0, y: 0 }, ...cells].map((cell) => ({ x: cell.x * SIDE, y: cell.y * SIDE }));
  const left = Math.min(...points.map((point) => point.x)) - SIDE;
  const top = Math.min(...points.map((point) => point.y)) - SIDE * 0.9;
  const width = Math.max(...points.map((point) => point.x)) + SIDE - left;
  const height = Math.max(...points.map((point) => point.y)) + SIDE * 0.9 - top;
  const place = (name: string): { x: number; y: number } => {
    const index = scene.orders.findIndex((order) => order.name === name);
    const point = points[index + 1] ?? points[0];
    return { x: point.x - left, y: point.y - top };
  };
  const last = scene.posts.at(-1);
  const ends = last?.order ? [last.from === last.order ? last.order : COORDINATOR, last.from === last.order ? COORDINATOR : last.order] : null;
  const from = ends && place(ends[0]);
  const to = ends && place(ends[1]);
  const middle = place(COORDINATOR);
  const waitsFor = (order: SwarmOrder): string[] => (order.state === 'waiting' ? order.dependsOn.filter((name) => scene.orders.some((item) => item.name === name && item.state !== 'done' && item.state !== 'unproven')) : []);
  const accepted = acceptedOrders(scene);
  const reviewers = new Map(scene.posts.filter((post) => post.order && scene.members.some((member) => member.role === 'Reviewer' && member.name === post.from)).map((post) => [post.order ?? '', post.from]));
  const all = scene.orders.length > 0 && accepted === scene.orders.length;
  return (
    <Stage width={width} height={height} zoom={zoom}>
      <svg width={width} height={height} aria-hidden="true">
        <defs><marker id="kp-sw-arrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0,0 8,4 0,8z" /></marker></defs>
        <polygon points={hexagon(middle.x, middle.y)} className={`kp-sw-hex ${scene.live ? 'is-working' : all ? 'is-done' : 'is-middle'}`} />
        {scene.orders.map((order) => { const spot = place(order.name); return <polygon key={order.name} points={hexagon(spot.x, spot.y)} className={`kp-sw-hex is-${order.state}`} />; })}
        {scene.orders.flatMap((order) => waitsFor(order).map((name) => {
          const a = place(order.name); const b = place(name);
          const long = Math.hypot(b.x - a.x, b.y - a.y);
          // Only between cells that touch: a longer line would run over somebody else.
          if (long > SIDE * 1.9) return null;
          const at = (part: number): { x: number; y: number } => ({ x: a.x + (b.x - a.x) * part, y: a.y + (b.y - a.y) * part });
          return <line key={`${order.name}:${name}`} className="kp-sw-wait" x1={at(0.38).x} y1={at(0.38).y} x2={at(0.62).x} y2={at(0.62).y} markerEnd="url(#kp-sw-arrow)" />;
        }))}
        {from && to && last && <line key={last.seq} className={`kp-sw-sent is-${last.tone}`} pathLength={1} x1={from.x} y1={from.y} x2={to.x} y2={to.y} />}
      </svg>
      <div className="kp-sw-cell is-middle" style={{ left: middle.x, top: middle.y }}>
        <SwarmFace name={COORDINATOR} size={56} status={scene.live ? 'running' : undefined} />
        <strong>Orchestrator</strong>
        <small className="cc-num">{accepted} of {scene.orders.length} done</small>
      </div>
      <>
        {scene.orders.map((order) => {
          const spot = place(order.name);
          const reviewer = reviewers.get(order.name);
          const passed = order.steps.filter((step) => step.state === 'ok' || step.state === 'warn').length;
          return (
            <button key={order.name} type="button" className={`kp-sw-cell is-${order.state}`} style={{ left: spot.x, top: spot.y }} onClick={() => onRead(order.name)} title={order.title.replace(/`/g, '')}>
              <strong>{order.name}</strong>
              <small className="cc-num">{waitsFor(order).length > 0 ? `After ${waitsFor(order)[0]}` : orderLabel(order.state)}<i> · {passed}/{order.steps.length}</i></small>
              <span>
                <SwarmFace name={order.name} size={44} status={order.state === 'working' ? 'running' : order.state === 'waiting' ? 'offline' : undefined} />
                {reviewer && <SwarmFace name={reviewer} size={28} />}
              </span>
            </button>
          );
        })}
      </>
    </Stage>
  );
}

function Mentions({ scene, zoom, onRead }: { scene: SwarmScene; zoom: number; onRead: (name: string) => void }): ReactElement {
  const width = 440;
  const height = 400;
  const names = scene.members.map((member) => member.name).filter((name) => name !== COORDINATOR);
  const place = new Map([[COORDINATOR, { x: width / 2, y: height / 2 - 10 }]]);
  names.forEach((name, index) => {
    const angle = (2 * Math.PI * index) / names.length - Math.PI / 2;
    place.set(name, { x: width / 2 + 160 * Math.cos(angle), y: height / 2 - 10 + 145 * Math.sin(angle) });
  });
  const most = Math.max(1, ...scene.edges.map((edge) => edge.count));
  return (
    <Stage width={width} height={height} zoom={zoom}>
      <svg width={width} height={height} aria-hidden="true">
        <defs><marker id="kp-sw-arrow-2" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="8" markerHeight="8" markerUnits="userSpaceOnUse" orient="auto"><path d="M0,0 8,4 0,8z" /></marker></defs>
        {scene.edges.map((edge) => {
          const a = place.get(edge.from); const b = place.get(edge.to);
          if (!a || !b) return null;
          const long = Math.hypot(b.x - a.x, b.y - a.y) || 1;
          const ux = (b.x - a.x) / long; const uy = (b.y - a.y) / long;
          // Two people who write to each other are two lines, side by side.
          return <line key={`${edge.from}:${edge.to}`} className="kp-sw-edge" strokeWidth={1 + (3 * edge.count) / most} markerEnd="url(#kp-sw-arrow-2)" x1={a.x + ux * 28 - uy * 5} y1={a.y + uy * 28 + ux * 5} x2={b.x - ux * 30 - uy * 5} y2={b.y - uy * 30 + ux * 5} />;
        })}
      </svg>
      <>
        {scene.members.map((member) => {
          const spot = place.get(member.name);
          if (!spot) return null;
          return (
            <button key={`${member.role}:${member.name}`} type="button" className="kp-sw-node" style={{ left: spot.x, top: spot.y }} onClick={() => onRead(member.name)}>
              <SwarmFace name={member.name} size={44} status={member.state === 'working' ? 'running' : undefined} />
              <strong>{member.name}</strong>
            </button>
          );
        })}
      </>
    </Stage>
  );
}
