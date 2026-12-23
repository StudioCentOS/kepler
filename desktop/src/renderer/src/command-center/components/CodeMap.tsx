import { useCallback, useEffect, useState, type ReactElement } from 'react';
import { FolderGit2, FolderOpen, RefreshCw, Search } from 'lucide-react';
import type { CodeFile, CodeLink, CodeMap as Map_, CodePart, Project, Repository } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { formatRelativeTime } from '../agentManagerHelpers';
import { columnsOf, partName, shortPart, trail } from '../codeMap';
import { Surface, SurfaceRow } from './Surface';
import { useFolderChoice } from './useFolderChoice';
import './codeMap.css';

const BOX = { width: 216, height: 52, across: 84, down: 16 };
const many = (count: number, one: string): string => `${count.toLocaleString('en')} ${one}${count === 1 ? '' : 's'}`;

function Drawing({ parts, links, chosen, onChoose }: { parts: CodePart[]; links: CodeLink[]; chosen: string | null; onChoose: (path: string) => void }): ReactElement {
  const columns = columnsOf(parts, links);
  const height = new Map<number, number>();
  for (const column of columns.values()) height.set(column, (height.get(column) ?? 0) + 1);
  const rows = Math.max(...height.values());
  const seen = new Map<number, number>();
  const place = new Map(
    parts.map(({ path }) => {
      const column = columns.get(path)!;
      const row = seen.get(column) ?? 0;
      seen.set(column, row + 1);
      const top = ((rows - height.get(column)!) * (BOX.height + BOX.down)) / 2;
      return [path, { x: 2 + column * (BOX.width + BOX.across), y: 2 + top + row * (BOX.height + BOX.down) }] as const;
    }),
  );
  const width = Math.max(...height.keys()) * (BOX.width + BOX.across) + BOX.width + 4;
  return (
    <svg className="kp-map-drawing" viewBox={`0 0 ${width} ${rows * (BOX.height + BOX.down)}`} style={{ maxWidth: width }} role="group" aria-label="The folders and which one uses which">
      <defs>
        <marker id="kp-map-end" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" markerUnits="userSpaceOnUse" orient="auto"><path d="M0 0 8 4 0 8z" /></marker>
      </defs>
      {links.map(({ from, to, files }) => {
        const a = place.get(from)!;
        const b = place.get(to)!;
        const ahead = a.x < b.x;
        const start = ahead ? a.x + BOX.width : a.x;
        const end = a.x === b.x ? b.x : ahead ? b.x : b.x + BOX.width;
        const bend = a.x === b.x ? -46 : (end - start) / 2;
        const y1 = a.y + BOX.height / 2;
        const y2 = b.y + BOX.height / 2;
        const on = chosen === from || chosen === to;
        return (
          <path
            key={`${from}>${to}`}
            className={`kp-map-link${on ? ' is-on' : chosen !== null ? ' is-far' : ''}`}
            d={`M${start} ${y1}C${start + bend} ${y1} ${a.x === b.x ? end + bend : end - bend} ${y2} ${end} ${y2}`}
            strokeWidth={Math.min(4, 1 + Math.log10(files) * 1.5)}
            markerEnd="url(#kp-map-end)"
          >
            <title>{`${many(files, 'file')} of ${partName(from)} use ${partName(to)}`}</title>
          </path>
        );
      })}
      {parts.map((part) => {
        const { x, y } = place.get(part.path)!;
        const near = chosen === null || chosen === part.path || links.some((link) => (link.from === chosen && link.to === part.path) || (link.to === chosen && link.from === part.path));
        return (
          <g
            key={part.path}
            className={`kp-map-part${chosen === part.path ? ' is-on' : ''}${near ? '' : ' is-far'}`}
            transform={`translate(${x} ${y})`}
            role="button"
            tabIndex={0}
            aria-pressed={chosen === part.path}
            aria-label={partName(part.path)}
            onClick={() => onChoose(part.path)}
            onKeyDown={(event) => {
              if (event.key === 'Enter' || event.key === ' ') {
                event.preventDefault();
                onChoose(part.path);
              }
            }}
          >
            <title>{partName(part.path)}</title>
            <rect width={BOX.width} height={BOX.height} rx="8" />
            <text x="12" y="22">{shortPart(part.path)}</text>
            <text x="12" y="39" className="is-small">{many(part.files, 'file')} · {many(part.lines, 'line')}</text>
          </g>
        );
      })}
    </svg>
  );
}

function FileRow({ file }: { file: CodeFile }): ReactElement {
  const [open, setOpen] = useState(false);
  const lists: Array<[string, string[]]> = [['Used by', file.used_by], ['Uses', file.uses], ['Written here', file.names]];
  return (
    <>
      <SurfaceRow title={file.path} note={`${many(file.lines, 'line')} · used by ${many(file.used_by.length, 'file')} · uses ${file.uses.length}`} active={open} onOpen={() => setOpen(!open)} />
      {open && (
        <li className="kp-map-file">
          {lists.filter(([, list]) => list.length > 0).map(([title, list]) => (
            <div key={title}>
              <h3>{title}</h3>
              <ul>{list.slice(0, 12).map((name, index) => <li key={`${name}-${index}`}>{name}</li>)}</ul>
              {list.length > 12 && <small>and {list.length - 12} more</small>}
            </div>
          ))}
          {lists.every(([, list]) => list.length === 0) && <small>Nothing imports it, and it imports nothing of this repository.</small>}
        </li>
      )}
    </>
  );
}

/** The map of a project's code: folders, who uses whom, and the files behind them. */
export function CodeMap({ project, repositories, onRefresh }: { project: Project; repositories: readonly Repository[]; onRefresh: () => Promise<void> }): ReactElement {
  const own = repositories.filter((repository) => repository.projectId === project.id && repository.localPath);
  const [picked, setPicked] = useState('');
  const repository = own.find(({ id }) => id === picked) ?? own[0];
  const [map, setMap] = useState<Map_ | null>(null);
  const [inside, setInside] = useState('');
  const [part, setPart] = useState<string | null>(null);
  const [search, setSearch] = useState('');
  const [found, setFound] = useState<{ total: number; files: CodeFile[] } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const folder = useFolderChoice();
  const id = repository?.id;

  const load = useCallback(async () => {
    setPart(null);
    setFound(null);
    setMap(id ? await api.getCodeMap(id, inside) : null);
  }, [id, inside]);
  useEffect(() => {
    setError('');
    load().catch((cause: unknown) => setError(cause instanceof Error ? cause.message : 'Could not read the map'));
  }, [load]);

  useEffect(() => {
    if (!id || (part === null && search.trim().length < 2)) {
      setFound(null);
      return undefined;
    }
    let current = true;
    const timer = window.setTimeout(() => {
      api
        .getCodeMapFiles(id, inside, part, search.trim())
        .then((files) => current && setFound(files))
        .catch((cause: unknown) => current && setError(cause instanceof Error ? cause.message : 'Could not read the files'));
    }, 200);
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
  }, [id, inside, part, search]);

  async function run(work: () => Promise<unknown>): Promise<void> {
    setBusy(true);
    setError('');
    try {
      await work();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : 'It did not work');
    } finally {
      setBusy(false);
    }
  }

  if (!repository) {
    return (
      <Surface title="Code map">
        {folder.sheet}
        {error && <div className="cc-alert" role="alert">{error}</div>}
        <p className="kp-sf-none">Choose the folder of {project.name} on this computer to see how its code holds together.</p>
        <div className="kp-sf-line">
          <button type="button" className="cc-btn cc-btn-sm cc-btn-primary" disabled={busy} onClick={() => void run(async () => { if (await api.chooseAndAttachLocalRepository(project.id, folder.pick)) await onRefresh(); })}>
            <FolderGit2 size={14} aria-hidden="true" /> Choose the folder
          </button>
        </div>
      </Surface>
    );
  }

  const read = Boolean(map?.read_at);
  const choose = (path: string): void => setPart(part === path ? null : path);
  const uses = map?.links.filter((link) => link.from === part) ?? [];
  const usedBy = map?.links.filter((link) => link.to === part) ?? [];
  const names = (links: CodeLink[], end: 'from' | 'to'): string => links.map((link) => partName(link[end])).join(', ') || 'nothing';
  return (
    <>
      {error && <div className="cc-alert" role="alert">{error}</div>}
      <Surface
        title="Code map"
        note={read && map ? `${many(map.files, 'file')}, ${many(map.lines, 'line')} · ${map.languages.map((language) => language.name).join(', ')} · read ${formatRelativeTime(map.read_at!)}${map.commit ? ` at ${map.commit.slice(0, 7)}` : ''}` : repository.fullName}
        side={
          <div className="kp-sf-line">
            {own.length > 1 && (
              <select className="cc-select" aria-label="Repository" value={repository.id} onChange={(event) => { setInside(''); setPicked(event.target.value); }}>
                {own.map((other) => <option key={other.id} value={other.id}>{other.fullName}</option>)}
              </select>
            )}
            {map && (
              <button type="button" className={`cc-btn cc-btn-sm${read ? '' : ' cc-btn-primary'}`} disabled={busy} onClick={() => void run(async () => { await api.indexRepository(repository.id, true); await load(); await onRefresh(); })}>
                <RefreshCw size={14} aria-hidden="true" /> {busy ? 'Reading…' : read ? 'Read again' : 'Read the code'}
              </button>
            )}
          </div>
        }
      >
        {!map && !error && <p className="kp-sf-none">Reading…</p>}
        {map && !read && <p className="kp-sf-none">Kepler has not read this code yet. It reads the files on this machine and sends nothing out.</p>}
        {read && map && map.parts.length === 0 && <p className="kp-sf-none">No Rust, TypeScript, JavaScript, Python or SQL here.</p>}
        {inside && (
          <nav className="kp-map-trail" aria-label="The open folder">
            {trail(inside).map(({ name, path }) => (
              <button key={path} type="button" disabled={path === inside} onClick={() => setInside(path)}>{name}</button>
            ))}
          </nav>
        )}
        {read && map && map.parts.length > 0 && (
          <>
            <div className="kp-map-wide"><Drawing parts={map.parts} links={map.links} chosen={part} onChoose={choose} /></div>
            <ul className="kp-sf-rows kp-map-narrow">
              {map.parts.map((row) => (
                <SurfaceRow key={row.path} title={partName(row.path)} note={`${many(row.files, 'file')} · used by ${map.links.filter((link) => link.to === row.path).length} · uses ${map.links.filter((link) => link.from === row.path).length}`} active={part === row.path} onOpen={() => choose(row.path)} />
              ))}
            </ul>
            <p className="kp-map-key">An arrow goes from the folder that uses to the one that is used. The thicker it is, the more files.{inside && ' Only what happens in this folder is here.'}</p>
          </>
        )}
      </Surface>
      {read && (
        <Surface
          title={part === null ? 'Files' : partName(part)}
          side={part !== null && map?.parts.some((row) => row.path === part && row.opens) && (
            <button type="button" className="cc-btn cc-btn-sm" onClick={() => setInside(part)}><FolderOpen size={14} aria-hidden="true" /> Open its map</button>
          )}
          note={part === null ? 'Choose a folder on the map, or look for a file, a function or a table.' : `Uses ${names(uses, 'to')}. Used by ${names(usedBy, 'from')}.`}
        >
          <div className="kp-sf-foot">
            <label className="kp-search-field">
              <Search size={14} aria-hidden="true" />
              <input type="search" aria-label="Find a file, a function or a table" placeholder="Find a file, a function or a table" value={search} onChange={(event) => setSearch(event.target.value)} />
            </label>
          </div>
          {found && (
            <>
              <ul className="kp-sf-rows">{found.files.map((file) => <FileRow key={file.path} file={file} />)}</ul>
              {found.total === 0 && <p className="kp-sf-none">Nothing with these words.</p>}
              {found.total > found.files.length && <p className="kp-sf-none">The {found.files.length} most used of {found.total}. Write a word to narrow them.</p>}
            </>
          )}
        </Surface>
      )}
    </>
  );
}
