import { useCallback, useEffect, useMemo, useRef, useState, type ReactElement } from 'react';
import type { Roadmap, RoadmapRow } from '../../../../shared/roadmap';
import { api } from '../apiClient';
import { byTheme, matches, STATE_WORDS, type RoadmapFilter } from '../roadmapRows';
import './roadmap.css';

const EVERY = 30_000;
const FILTERS: ReadonlyArray<{ id: RoadmapFilter; label: string }> = [
  { id: 'all', label: 'Everything' },
  { id: 'mine', label: 'Waiting for me' },
  { id: 'nobody', label: 'Followed by nobody' },
];

const dayStart = (): string => new Date(new Date().setHours(0, 0, 0, 0)).toISOString();
const when = (at: string): string => new Date(at).toLocaleString([], { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
const reason = (error: unknown): string => (error instanceof Error ? error.message : 'The server did not answer');

function RowDetails({ row, id }: { row: RoadmapRow; id: string }): ReactElement {
  return (
    <dl id={id} className="kp-road-more">
      {row.words && <div><dt>What was asked</dt><dd translate="no">{row.words}</dd></div>}
      {row.reason && <div><dt>{row.waitingForOwner ? 'What you decide' : 'Why it stopped'}</dt><dd translate="no">{row.reason}</dd></div>}
      {row.proof && (
        <div>
          <dt>{row.state === 'dropped' ? 'Why it was dropped' : row.closed ? 'Proof' : 'Checked'}</dt>
          <dd translate="no">{[row.proof.saw, row.proof.where, row.proof.machine].filter(Boolean).join(' · ')}</dd>
        </div>
      )}
      {!row.proof && !row.ticked && row.evidence.length > 0 && <div><dt>Checked</dt><dd translate="no">{row.evidence.join(' · ')}</dd></div>}
      {row.doubleOf && <div><dt>The work is in</dt><dd translate="no">{row.doubleOf}</dd></div>}
      {row.closedAt && (
        <div>
          <dt>{row.ticked ? 'Ticked by the owner' : 'Closed'}</dt>
          <dd translate="no">{[row.closedBy, when(row.closedAt)].filter(Boolean).join(' · ')}</dd>
        </div>
      )}
      <div><dt>Asked on</dt><dd translate="no">{`${when(row.createdAt)} · ${row.project} · ${row.key}`}</dd></div>
    </dl>
  );
}

function Row({ row, busy, onTick }: { row: RoadmapRow; busy: boolean; onTick: (row: RoadmapRow) => void }): ReactElement {
  const [open, setOpen] = useState(false);
  const title = `road-${row.id}`;
  const details = `${title}-more`;
  return (
    <li className={row.closed ? 'is-closed' : undefined}>
      <label className="kp-road-box">
        <input type="checkbox" checked={row.closed} disabled={!row.mine} aria-busy={busy || undefined} aria-labelledby={title} onChange={() => onTick(row)} />
      </label>
      <button type="button" aria-expanded={open} aria-controls={open ? details : undefined} onClick={() => setOpen(!open)}>
        <strong id={title} translate="no">{row.title}</strong>
        <small>
          <span className={`kp-road-state is-${row.state}`}>{STATE_WORDS[row.state]}</span>
          {row.waitingForOwner && <b>Waiting for me</b>}
          {row.personal && <span>Personal</span>}
          {row.follower ? <span translate="no">{row.follower}</span> : !row.closed && <span>Followed by nobody</span>}
          {row.followerStopped && <b>Stopped</b>}
        </small>
      </button>
      {open && <RowDetails row={row} id={details} />}
    </li>
  );
}

/** Every request of the owner under its theme. The boxes are the owner's: an agent closes a row with a proof. */
export function RoadmapPage({ query }: { query: string }): ReactElement {
  const [map, setMap] = useState<Roadmap | null>(null);
  const [error, setError] = useState('');
  const [filter, setFilter] = useState<RoadmapFilter>('all');
  const [project, setProject] = useState('');
  const [busy, setBusy] = useState('');
  const read = useCallback(async () => {
    try {
      setMap(await api.roadmap(dayStart()));
      setError('');
    } catch (failure) {
      setError(reason(failure));
    }
  }, []);
  useEffect(() => {
    const look = (): void => { if (!document.hidden) void read(); };
    look();
    const timer = window.setInterval(look, EVERY);
    document.addEventListener('visibilitychange', look);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', look);
    };
  }, [read]);

  const page = useRef<HTMLDivElement>(null);
  const ticked = useRef<number | null>(null);
  const boxes = (): HTMLInputElement[] => [...(page.current?.querySelectorAll<HTMLInputElement>('input[type=checkbox]') ?? [])];
  // A ticked row can leave the list. Who works with the keyboard goes on from the row that took its place.
  useEffect(() => {
    const at = ticked.current;
    ticked.current = null;
    if (at === null || (document.activeElement && document.activeElement !== document.body)) return;
    const left = boxes();
    (left[Math.min(at, left.length - 1)] ?? page.current?.querySelector<HTMLElement>('[aria-pressed=true]'))?.focus();
  }, [map]);

  const tick = (row: RoadmapRow): void => {
    if (busy) return;
    const at = boxes().findIndex((box) => box === document.activeElement);
    ticked.current = at < 0 ? null : at;
    setBusy(row.id);
    api.tickRequest(row.id, !row.closed)
      .then(read, (failure) => setError(reason(failure)))
      .finally(() => setBusy(''));
  };
  const rows = useMemo(() => map?.rows ?? [], [map]);
  const projects = useMemo(() => [...new Map(rows.map((row) => [row.projectId, row.project]))].sort((a, b) => a[1].localeCompare(b[1])), [rows]);
  const themes = useMemo(
    () => byTheme(rows, (row) => matches(row, filter, query, project), (row) => !project || row.projectId === project),
    [rows, filter, query, project],
  );

  if (!map) return <p className="kp-hb-empty" role={error ? 'alert' : 'status'}>{error || 'Reading the Roadmap…'}</p>;
  const closed = rows.filter((row) => row.closed).length;
  return (
    <div className="kp-road" ref={page}>
      <div className="kp-road-bar">
        <p><b>{`${closed} / ${rows.length}`}</b> <span>closed</span></p>
        <div className="kp-hb-seg" role="group" aria-label="Which rows">
          {FILTERS.map(({ id, label }) => (
            <button key={id} type="button" aria-pressed={filter === id} onClick={() => setFilter(id)}>{label}</button>
          ))}
        </div>
        {projects.length > 1 && (
          <select className="cc-input" aria-label="Project" value={project} onChange={(event) => setProject(event.target.value)}>
            <option value="">All projects</option>
            {projects.map(([id, name]) => <option key={id} value={id} translate="no">{name}</option>)}
          </select>
        )}
      </div>
      {error && <p className="kp-hb-error" role="alert">{error}</p>}
      {themes.length === 0 && <p className="kp-hb-empty">{rows.length ? 'No row is like this.' : 'No request is written yet.'}</p>}
      {themes.map(({ theme, rows: shown, closed: done, total }) => (
        <details key={theme.toLowerCase()} open>
          <summary>
            {theme ? <span translate="no">{theme}</span> : <span>Without a theme</span>}
            <small translate="no">{`${done} / ${total}`}</small>
          </summary>
          <ul>{shown.map((row) => <Row key={row.id} row={row} busy={busy === row.id} onTick={tick} />)}</ul>
        </details>
      ))}
      {map.personal.total > 0 && (
        <p className="kp-road-personal"><span>Personal rows of other people</span>: <b>{`${map.personal.closed} / ${map.personal.total}`}</b></p>
      )}
    </div>
  );
}
