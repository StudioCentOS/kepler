// The Brain of a project as a vault: files on the left, notes in tabs, what connects on the right.
import { useCallback, useEffect, useMemo, useRef, useState, type ReactElement, lazy, Suspense } from 'react';
import { Code2, FilePlus, FolderInput, FolderOutput, GraduationCap, ListChecks, MoreHorizontal, Network, PanelLeft, PanelRight, Pencil, Search, Trash2, X } from 'lucide-react';
import type { Project } from '../../../../shared/commandCenter';
import type { BrainNoteRecord, BrainNoteScope, BrainNotesView } from '../../../../shared/brainNotes';
import { api } from '../apiClient';
import { brainCare } from '../brainCare';
import { saveVault } from '../vaultExport';
import { AnchoredMenu } from '../components/AnchoredMenu';
import { SideSheet } from '../components/UiStates';
import { UndoBar } from '../components/UndoBar';
import { brainHealth, brainLinks, isFile, linksOf, linkTarget, noteName } from '../brainGraph';
import { BrainBeside } from '../components/BrainBeside';
import { plain, searchNotes } from '../noteSearch';
import { MarkdownView, WikiContext, type Wiki } from '../MarkdownView';
import { afterRename, backlinks, findNote, firstNote, groupOf, headings, linkedOnly, noteGraph, vaultOf, vaultsOf, type Vault } from '../vaultModel';
import { GraphPane, graphGroups, VAULT_COLORS } from '../components/vault/GraphPane';
import { Switcher } from '../components/vault/Switcher';
import { VaultLessons } from '../components/vault/VaultLessons';
import { VaultTrash } from '../components/vault/VaultTrash';
import { VaultTree, type TreeTarget } from '../components/vault/VaultTree';
import './brainVault.css';

// The editor and its Markdown parser load when a note is first opened.
const VaultImport = lazy(() => import('../components/vault/VaultImport').then((m) => ({ default: m.VaultImport })));
const NoteEditor = lazy(() => import('../components/vault/NoteEditor').then((m) => ({ default: m.NoteEditor })));

export interface BrainFocus {
  scope: BrainNoteScope;
  agentId?: string;
}

interface Props {
  projects: Project[];
  activeProjectId: string | null;
  focus?: BrainFocus;
  onToast: (message: string) => void;
}

const GRAPH = 'graph';
/** Notes kept in tabs; opening one more lets go of the oldest. */
const MAX_TABS = 8;
const cssColor = (color: string): string => (color.startsWith('--') ? `var(${color})` : color);

// The note read last in each project, so a Brain opens where it was left. Private mode has no storage.
const lastKey = (projectId: string): string => `kepler.brain.last.${projectId}`;
const lastRead = (projectId: string): string | null => {
  try {
    return localStorage.getItem(lastKey(projectId));
  } catch {
    return null;
  }
};
const remember = (projectId: string, id: string): void => {
  try {
    localStorage.setItem(lastKey(projectId), id);
  } catch {
    // Nothing to do: the next visit opens on the first note.
  }
};
const reason = (cause: unknown, fallback: string): string => (cause instanceof Error ? cause.message : fallback);

export function BrainVault({ projects, activeProjectId, focus, onToast }: Props): ReactElement {
  const [chosen, setChosen] = useState('');
  const project = projects.find((p) => p.id === chosen) ?? projects.find((p) => p.id === activeProjectId) ?? projects[0];
  const projectId = project?.id;
  const [data, setData] = useState<BrainNotesView | null>(null);
  const [error, setError] = useState('');
  const [tabs, setTabs] = useState<string[]>([GRAPH]);
  const [active, setActive] = useState(GRAPH);
  const [query, setQuery] = useState('');
  const [source, setSource] = useState(false);
  const [jump, setJump] = useState<{ line: number; at: number } | null>(null);
  const [switching, setSwitching] = useState(false);
  // On a phone the list covers the page and is where it starts; opening a note puts it away.
  const [left, setLeft] = useState(true);
  // Closed until asked for: beside the right panel it squeezed the note to one word a line.
  const [right, setRight] = useState(false);
  const [naming, setNaming] = useState('');
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [rowMenu, setRowMenu] = useState<{ anchor: HTMLElement; target: TreeTarget } | null>(null);
  const closeRowMenu = useCallback(() => setRowMenu(null), []);
  const [gone, setGone] = useState<{ ids: string[]; name: string } | null>(null);
  const forget = useCallback(() => setGone(null), []);
  const [trashOpen, setTrashOpen] = useState(false);
  const [lessonsOpen, setLessonsOpen] = useState(false);
  const [hidden, setHidden] = useState<string[]>([]);
  const [loose, setLoose] = useState(false);
  const [unwritten, setUnwritten] = useState(false);
  const [menu, setMenu] = useState<HTMLElement | null>(null);
  const closeMenu = useCallback(() => setMenu(null), []);

  useEffect(() => setChosen(''), [activeProjectId]);

  // Only the last request counts: a slow answer for the project just left must not replace this one.
  const asked = useRef(0);
  const load = useCallback(async (): Promise<void> => {
    if (!projectId) return;
    const mine = ++asked.current;
    setError('');
    try {
      const view = await api.getBrainNotes(projectId);
      if (mine === asked.current) setData(view);
    } catch (cause) {
      if (mine !== asked.current) return;
      setData(null);
      setError(reason(cause, 'Unable to load the Brain.'));
    }
  }, [projectId]);

  const [importing, setImporting] = useState(false);
  const [checking, setChecking] = useState(false);
  // The project whose first note has been opened: done once, so closing it later stays closed.
  const greeted = useRef<string | undefined>(undefined);

  useEffect(() => {
    greeted.current = undefined;
    setData(null);
    setTabs([GRAPH]);
    setActive(GRAPH);
    setImporting(false);
    setQuery('');
    setHidden([]);
    setPicked(new Set());
    setGone(null);
    setTrashOpen(false);
    setLessonsOpen(false);
    void load();
  }, [load]);

  const notes = useMemo(() => data?.notes ?? [], [data]);
  const vaults = useMemo(() => (data && project ? vaultsOf(data, project.name) : []), [data, project]);
  const links = useMemo(() => brainLinks(notes), [notes]);
  const note = notes.find((n) => n.id === active);
  const names = useMemo(() => [...new Set(notes.map((n) => noteName(n.title)))].sort(), [notes]);
  const groups = useMemo(
    () => graphGroups(notes.map(groupOf), (id) => (id.startsWith(':') ? (vaults.find((v) => v.scope === id.slice(1))?.label ?? 'Agents') : id)),
    [notes, vaults],
  );
  const whole = useMemo(() => {
    const graph = noteGraph(hidden.length ? notes.filter((n) => !hidden.includes(groupOf(n))) : notes, { missing: unwritten });
    return loose ? graph : linkedOnly(graph);
  }, [notes, hidden, loose, unwritten]);
  const near = useMemo(() => (note && right ? noteGraph(notes, { around: note.id, missing: true }) : null), [notes, note, right]);
  const health = useMemo(() => brainHealth(notes, links), [notes, links]);
  const care = useMemo(() => brainCare(notes), [notes]);
  const toCheck = care.reduce((sum, group) => sum + (group.choice ? 0 : group.items.length), 0);
  const search = useMemo(() => searchNotes(notes, query), [notes, query]);

  const open = useCallback((id: string): void => {
    setTabs((all) => {
      if (all.includes(id)) return all;
      const kept = all.filter((tab) => tab !== GRAPH);
      return [GRAPH, ...kept.slice(-(MAX_TABS - 1)), id];
    });
    if (projectId && id !== GRAPH) remember(projectId, id);
    setActive(id);
    setJump(null);
    if (window.innerWidth <= 760) setLeft(false);
  }, [projectId]);
  const shut = (...ids: string[]): void => {
    const rest = tabs.filter((t) => !ids.includes(t));
    setTabs(rest.length ? rest : [GRAPH]);
    if (ids.includes(active)) setActive(rest[rest.length - 1] ?? GRAPH);
  };

  /** Deleting asks nothing, because it can be undone here and for thirty days in the trash. */
  const remove = async ({ name, notes: chosen }: TreeTarget): Promise<void> => {
    const ids = chosen.map((n) => n.id);
    if (ids.length === 0) return;
    shut(...ids);
    setPicked(new Set());
    setData((view) => view && { ...view, notes: view.notes.filter((n) => !ids.includes(n.id)) });
    try {
      const { notes: moved, refused } = await api.trashBrainNotes(projectId!, ids);
      setGone({ ids: moved.map((n) => n.id), name });
      if (refused > 0) {
        onToast(`${refused} ${refused === 1 ? 'note was' : 'notes were'} not yours to delete.`);
        await load();
      }
    } catch (cause) {
      onToast(reason(cause, 'Nothing was deleted.'));
      await load();
    }
  };
  const putBack = async (ids: string[]): Promise<boolean> => {
    try {
      const { notes: back } = await api.trashBrainNotes(projectId!, ids, true);
      const known = new Set(back.map((n) => n.id));
      setData((view) => view && { ...view, notes: [...view.notes.filter((n) => !known.has(n.id)), ...back] });
      setGone(null);
      if (back.length === 1) open(back[0]!.id);
      if (back.length < ids.length) onToast('Some notes could not come back.');
      return back.length === ids.length;
    } catch (cause) {
      onToast(reason(cause, 'Not put back.'));
      return false;
    }
  };

  /** The page shows the change at once; the store's copy replaces it when it answers. */
  const put = (next: BrainNoteRecord): void => setData((view) => view && { ...view, notes: view.notes.map((n) => (n.id === next.id ? next : n)) });
  const change = async (target: BrainNoteRecord, patch: { title?: string; content?: string; status?: string; tags?: string[] }): Promise<void> => {
    put({ ...target, ...patch });
    try {
      put((await api.updateBrainNote(projectId!, target.id, patch)).note);
    } catch (cause) {
      onToast(reason(cause, 'The change was not saved.'));
      await load();
    }
  };

  const rename = async (target: BrainNoteRecord, title: string): Promise<void> => {
    const next = title.trim().replace(/^\/+|\/+$/g, '');
    if (!next || next === target.title) return;
    const linked = afterRename(notes, target, next);
    await change(target, { title: next });
    for (const { note: other, content } of linked) await change(other.id === target.id ? { ...other, title: next } : other, { content });
  };

  const create = async (vault: Pick<Vault, 'scope' | 'agentId'>, title: string): Promise<void> => {
    try {
      const { note: made } = await api.createBrainNote(projectId!, { scope: vault.scope, agentId: vault.agentId, kind: 'context', title, content: '' });
      setData((view) => view && { ...view, notes: [...view.notes, made] });
      open(made.id);
      setNaming(made.id);
    } catch (cause) {
      onToast(reason(cause, 'The note was not created.'));
    }
  };
  /** A new note with the first free name. */
  const blank = (vault: Vault, folder: string): void => {
    let title = `${folder}Untitled`;
    for (let i = 2; notes.some((n) => vaultOf(n) === vault.id && n.title === title); i += 1) title = `${folder}Untitled ${i}`;
    void create(vault, title);
  };
  const save = (): void => {
    saveVault(project!.name, notes, vaults)
      .then((folder) => folder && onToast(`Saved ${notes.length} notes in "${folder}".`))
      .catch((cause: unknown) => onToast(reason(cause, 'The folder was not saved.')));
  };
  const here = vaults.find((v) => note && v.id === vaultOf(note)) ?? vaults[0];

  const wiki = useMemo((): Wiki => {
    const vault = note ? vaultOf(note) : 'project';
    const mine = (target: string): boolean => !linkTarget(target) && target.includes('#');
    return {
      exists: (target) => mine(target) || Boolean(findNote(notes, target, vault)),
      open: (target) => {
        const found = mine(target) ? note : findNote(notes, target, vault);
        if (!found) {
          if (isFile(linkTarget(target))) onToast('This is a file of the original folder. The Brain keeps only the notes.');
          else if (here) void create(here, linkTarget(target));
          return;
        }
        open(found.id);
        // [[Note#Heading]] goes to that heading.
        const wanted = target.split('#').slice(1).pop()?.replace(/\\$/, '').trim().toLowerCase();
        const line = wanted && headings(found.content).find((h) => h.text.toLowerCase() === wanted)?.line;
        if (line) setJump({ line, at: Date.now() });
      },
    };
  }, [notes, note, here, open]); // eslint-disable-line react-hooks/exhaustive-deps

  // A Brain opens on something to read. The graph is one click away.
  useEffect(() => {
    if (!data || !projectId || greeted.current === projectId) return;
    greeted.current = projectId;
    // A phone shows the list first: opening a note there would hide it.
    if (focus || window.innerWidth <= 760) return;
    const first = firstNote(data.notes, lastRead(projectId));
    if (first) open(first.id);
  }, [data, projectId, focus, open]);

  // With many tabs the open one can be out of sight.
  useEffect(() => {
    document.querySelector('.kp-vault-main [role="tablist"] .is-active')?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
  }, [active]);

  // The sidebar asks for one vault: open its first note, or start one.
  useEffect(() => {
    if (!focus || !data) return;
    const vault = focus.scope === 'agent' ? `agent:${focus.agentId}` : focus.scope;
    const first = data.notes.find((n) => vaultOf(n) === vault);
    if (first) open(first.id);
  }, [focus, data === null]); // eslint-disable-line react-hooks/exhaustive-deps

  if (!project) return <div className="kp-vault-state">Create a project to give it a Brain.</div>;
  if (error) {
    return (
      <div className="kp-vault-state" role="alert">
        <p>{error}</p>
        <button type="button" className="kp-vault-btn" onClick={() => void load()}>
          Try again
        </button>
      </div>
    );
  }
  if (!data) return <div className="kp-vault-state" aria-busy="true">Loading the Brain…</div>;

  const vaultLabel = (n: BrainNoteRecord): string => vaults.find((v) => v.id === vaultOf(n))?.label ?? 'Agent';
  const outgoing = note && right ? linksOf(note) : [];
  const incoming = note && right ? backlinks(notes, note) : [];
  const outline = note && right ? headings(note.content) : [];
  const folder = note ? note.title.slice(0, note.title.length - noteName(note.title).length) : '';
  const fromMenu = (act: () => void) => () => {
    setMenu(null);
    act();
  };

  return (
    <WikiContext.Provider value={wiki}>
      <div
        className={`kp-vault${left ? ' has-left' : ''}${right && note ? ' has-right' : ''}`}
        onKeyDown={(e) => {
          if (!(e.ctrlKey || e.metaKey)) return;
          const act = { o: () => setSwitching(true), e: () => setSource((s) => !s), g: () => open(GRAPH) }[e.key];
          if (act) {
            e.preventDefault();
            act();
          }
        }}
      >
        {left && (
          <aside className="kp-vault-files" aria-label="Files">
            <div className="kp-vault-bar">
              <select className="cc-input" aria-label="Project vaults" value={project.id} onChange={(e) => setChosen(e.target.value)}>
                {projects.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </select>
              <button type="button" aria-label="Open or create a note" title="Open or create (Ctrl+O)" onClick={() => setSwitching(true)}>
                <FilePlus size={15} aria-hidden="true" />
              </button>
              <button type="button" aria-label="More about the notes" aria-haspopup="menu" aria-expanded={menu !== null} onClick={(e) => setMenu(menu ? null : e.currentTarget)}>
                <MoreHorizontal size={15} aria-hidden="true" />
                {toCheck > 0 && <i aria-hidden="true" />}
              </button>
            </div>
            {menu && (
              <AnchoredMenu anchor={menu} onClose={closeMenu} label="More about the notes" className="kp-vault-menu">
                <button type="button" role="menuitem" onClick={fromMenu(() => setImporting(true))}>
                  <FolderInput size={14} aria-hidden="true" /> Import a folder
                </button>
                {notes.length > 0 && (
                  <button type="button" role="menuitem" onClick={fromMenu(save)}>
                    <FolderOutput size={14} aria-hidden="true" /> Save as a folder for Obsidian
                  </button>
                )}
                {notes.length > 0 && (
                  <button type="button" role="menuitem" onClick={fromMenu(() => setChecking(true))}>
                    <ListChecks size={14} aria-hidden="true" /> Check the notes <small>{toCheck === 0 ? 'all good' : toCheck}</small>
                  </button>
                )}
                <button type="button" role="menuitem" onClick={fromMenu(() => setLessonsOpen(true))}>
                  <GraduationCap size={14} aria-hidden="true" /> What the reviews taught
                </button>
                <button type="button" role="menuitem" onClick={fromMenu(() => setTrashOpen(true))}>
                  <Trash2 size={14} aria-hidden="true" /> Deleted notes
                </button>
              </AnchoredMenu>
            )}
            <label className="kp-vault-search">
              <Search size={13} aria-hidden="true" />
              <input type="search" aria-label="Search notes" placeholder="Search text or #tag" value={query} onChange={(e) => setQuery(e.target.value)} />
            </label>
            {query.trim() ? (
              <>
                <p className="kp-vault-count" role="status">
                  {search.total === 0 ? 'Nothing found.' : `${search.total} ${search.total === 1 ? 'note' : 'notes'}${search.total > search.found.length ? `, the first ${search.found.length} here` : ''}`}
                </p>
                <ul className="kp-vault-results">
                  {search.found.map(({ note: n, line }) => (
                    <li key={n.id}>
                      <button type="button" aria-current={n.id === note?.id || undefined} onClick={() => open(n.id)}>
                        <b>{noteName(n.title)}</b>
                        <small>{n.title.includes('/') ? n.title.split('/').slice(0, -1).join(' / ') : vaultLabel(n)}</small>
                        {line && <span>{line}</span>}
                      </button>
                    </li>
                  ))}
                </ul>
                <BrainBeside query={query} />
              </>
            ) : (
              <VaultTree vaults={vaults} notes={notes} current={note?.id} unavailable={data.unavailable} onOpen={open} onNew={blank} onMove={(target, title) => void rename(target, title)} picked={picked} onPick={setPicked} onMenu={(anchor, target) => setRowMenu({ anchor, target })} onDelete={(target) => void remove(target)} />
            )}
            {picked.size > 1 && (
              <div className="kp-files-picked" role="status">
                <span>{picked.size} notes chosen</span>
                <button type="button" onClick={() => setPicked(new Set())}>Clear</button>
                <button type="button" className="is-danger" onClick={() => void remove({ name: `${picked.size} notes`, notes: notes.filter((n) => picked.has(n.id)) })}>
                  <Trash2 size={13} aria-hidden="true" /> Delete
                </button>
              </div>
            )}
            {rowMenu && (
              <AnchoredMenu anchor={rowMenu.anchor} onClose={closeRowMenu} label={`More about ${rowMenu.target.name}`} className="kp-vault-menu">
                {rowMenu.target.folder && (
                  <button type="button" role="menuitem" onClick={() => { closeRowMenu(); blank(rowMenu.target.folder!.vault, rowMenu.target.folder!.path); }}>
                    <FilePlus size={14} aria-hidden="true" /> New note here
                  </button>
                )}
                {!rowMenu.target.folder && rowMenu.target.notes.length === 1 && (
                  <button type="button" role="menuitem" onClick={() => { closeRowMenu(); open(rowMenu.target.notes[0]!.id); setNaming(rowMenu.target.notes[0]!.id); }}>
                    <Pencil size={14} aria-hidden="true" /> Rename
                  </button>
                )}
                {/* A whole vault is not one press away from the trash. */}
                {rowMenu.target.folder?.path !== '' && (
                  <button type="button" role="menuitem" className="is-danger" onClick={() => { closeRowMenu(); void remove(rowMenu.target); }}>
                    <Trash2 size={14} aria-hidden="true" /> Delete {rowMenu.target.folder ? 'folder' : rowMenu.target.notes.length > 1 ? rowMenu.target.name : ''}
                    {rowMenu.target.folder && <small>{rowMenu.target.notes.length === 1 ? '1 note' : `${rowMenu.target.notes.length} notes`}</small>}
                  </button>
                )}
              </AnchoredMenu>
            )}
          </aside>
        )}

        <section className="kp-vault-main">
          <header>
            <button type="button" aria-label="Files" aria-pressed={left} onClick={() => setLeft(!left)}>
              <PanelLeft size={15} aria-hidden="true" />
            </button>
            <div role="tablist" aria-label="Open notes">
              {tabs.map((id) => {
                const item = notes.find((n) => n.id === id);
                if (id !== GRAPH && !item) return null;
                return (
                  <span key={id} className={id === active ? 'is-active' : ''}>
                    <button type="button" role="tab" aria-selected={id === active} title={item?.title ?? 'Graph (Ctrl+G)'} onClick={() => open(id)} onAuxClick={(e) => e.button === 1 && item && shut(id)}>
                      {item ? <span>{noteName(item.title)}</span> : <><Network size={13} aria-hidden="true" /> Graph</>}
                    </button>
                    {id !== GRAPH && (
                      <button type="button" aria-label={`Close ${noteName(item!.title)}`} onClick={() => shut(id)}>
                        <X size={11} aria-hidden="true" />
                      </button>
                    )}
                  </span>
                );
              })}
            </div>
            {note && (
              <>
                <button type="button" aria-label="Delete note" title="Delete note" onClick={() => void remove({ name: noteName(note.title), notes: [note] })}>
                  <Trash2 size={15} aria-hidden="true" />
                </button>
                <button type="button" aria-label="Source mode" title="Source (Ctrl+E)" aria-pressed={source} onClick={() => setSource(!source)}>
                  <Code2 size={15} aria-hidden="true" />
                </button>
                <button type="button" aria-label="Links and properties" aria-pressed={right} onClick={() => setRight(!right)}>
                  <PanelRight size={15} aria-hidden="true" />
                </button>
              </>
            )}
          </header>

          {note ? (
            <article key={note.id} className="kp-note">
              <p>
                <span style={{ background: VAULT_COLORS[note.scope] }} />
                {vaultLabel(note)}
                {folder && ` / ${folder.split('/').filter(Boolean).join(' / ')}`}
              </p>
              <textarea
                key={note.title}
                rows={1}
                className="kp-note-title"
                aria-label="Note name"
                title="A slash in the name puts the note in a folder"
                autoFocus={naming === note.id}
                onFocus={(e) => naming === note.id && e.currentTarget.select()}
                maxLength={Math.max(1, 200 - folder.length)}
                defaultValue={noteName(note.title)}
                onBlur={(e) => {
                  setNaming('');
                  const name = e.currentTarget.value.replace(/\s+/g, ' ').trim();
                  if (name && name !== noteName(note.title)) void rename(note, `${folder}${name}`);
                }}
                onKeyDown={(e) => {
                  if (e.key !== 'Enter') return;
                  e.preventDefault();
                  e.currentTarget.blur();
                }}
              />
              <Suspense fallback={<div className="kp-md" aria-busy="true" />}>
                <NoteEditor content={note.content} names={names} wiki={wiki} source={source} title={noteName(note.title)} jump={jump} onSave={(content) => void change(note, { content })} />
              </Suspense>
            </article>
          ) : (
            <div className="kp-vault-graph">
              <div className="kp-vault-filters">
                {groups.map((group) => (
                  <button
                    key={group.id}
                    type="button"
                    aria-pressed={!hidden.includes(group.id)}
                    title={`${group.count} notes`}
                    onClick={() => setHidden((all) => (all.includes(group.id) ? all.filter((id) => id !== group.id) : [...all, group.id]))}
                  >
                    <i style={{ background: cssColor(group.color) }} />
                    {group.label}
                  </button>
                ))}
                <span>
                  {health.orphans.length > 0 && (
                    <label>
                      <input type="checkbox" checked={loose} onChange={(e) => setLoose(e.target.checked)} /> {health.orphans.length} with no links
                    </label>
                  )}
                  {health.missing > 0 && (
                    <label>
                      <input type="checkbox" checked={unwritten} onChange={(e) => setUnwritten(e.target.checked)} /> {health.missing} not written yet
                    </label>
                  )}
                </span>
              </div>
              <GraphPane
                graph={whole}
                groups={groups}
                query={query}
                onOpen={(node) => {
                  if (node.kind !== 'missing') open(node.id);
                  else if (vaults[0]) void create(vaults[0], node.label);
                }}
              />
              {notes.length > 0 && whole.nodes.length === 0 && (
                <div className="kp-vault-hint">
                  <h2>No links yet</h2>
                  <p>Write [[the name of a note]] inside another one and the two are joined here.</p>
                </div>
              )}
              {notes.length === 0 && vaults[0] && (
                <div className="kp-vault-hint">
                  <h2>No notes yet</h2>
                  <p>What you write here is what the agents of {project.name} read before they work: rules, decisions, how things are done.</p>
                  <div>
                    <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => blank(vaults[0]!, '')}>Write the first note</button>
                    {projectId && (
                      <button type="button" className="cc-btn cc-btn-sm" onClick={() => setImporting(true)}>Import a folder</button>
                    )}
                  </div>
                </div>
              )}
            </div>
          )}
        </section>

        {right && note && (
          <aside className="kp-vault-aside" aria-label="Links and properties">
            <h3>Properties</h3>
            <label className="kp-vault-switch">
              <input type="checkbox" checked={note.status === 'active'} onChange={(e) => void change(note, { status: e.target.checked ? 'active' : 'draft' })} />
              Agents read this note
            </label>
            <label>
              Tags
              <input
                key={note.tags.join()}
                className="cc-input"
                defaultValue={note.tags.join(', ')}
                onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
                onBlur={(e) => {
                  const tags = [...new Set(e.currentTarget.value.split(',').map((t) => t.trim().replace(/^#/, '')).filter(Boolean))];
                  if (tags.join() !== note.tags.join()) void change(note, { tags });
                }}
              />
            </label>
            <p>
              Changed {new Date(note.updatedAt).toLocaleDateString()} · version {note.version}
            </p>
            {(note.scope === 'agent' && data.teamId) || note.scope === 'team' ? (
              <button
                type="button"
                className="kp-vault-btn"
                onClick={() =>
                  api
                    .promoteBrainNote(project.id, note.id, { targetScope: note.scope === 'agent' ? 'team' : 'project' })
                    .then(load)
                    .then(() => onToast('Copied.'))
                    .catch((cause: unknown) => onToast(reason(cause, 'Not copied.')))
                }
              >
                Copy to {note.scope === 'agent' ? 'team' : 'project'}
              </button>
            ) : null}

            {outline.length > 0 && (
              <>
                <h3>Outline</h3>
                {outline.map((h) => (
                  <button key={h.line} type="button" style={{ paddingLeft: 6 + (h.level - 1) * 10 }} onClick={() => setJump({ line: h.line, at: Date.now() })}>
                    {h.text}
                  </button>
                ))}
              </>
            )}
            {incoming.length > 0 && <h3>Linked from {incoming.length}</h3>}
            {incoming.map(({ note: other, line }) => (
              <button key={other.id} type="button" onClick={() => open(other.id)}>
                <b>{noteName(other.title)}</b>
                <span>{plain(line)}</span>
              </button>
            ))}
            {outgoing.length > 0 && (
              <>
                <h3>Links to {outgoing.length}</h3>
                <MarkdownView markdown={outgoing.map((title) => `- [${noteName(title)}](#wiki=${encodeURIComponent(title)})`).join('\n')} />
              </>
            )}
            {near && near.nodes.length > 1 && <h3>Around this note</h3>}
            {near && near.nodes.length > 1 && (
              <GraphPane
                compact
                graph={near}
                groups={groups}
                current={note.id}
                onOpen={(node) => (node.kind === 'missing' ? wiki.open(node.label) : open(node.id))}
              />
            )}
          </aside>
        )}

        {switching && (
          <Switcher notes={notes} vaultLabel={vaultLabel} onOpen={open} onCreate={(title) => here && void create(here, title)} onClose={() => setSwitching(false)} />
        )}
        <SideSheet open={importing} title="Import a folder" subtitle="Markdown notes, such as an Obsidian vault." onClose={() => setImporting(false)}>
          <Suspense fallback={null}>{importing && projectId && <VaultImport projectId={projectId} vaults={vaults} notes={notes} onDone={load} onToast={onToast} />}</Suspense>
        </SideSheet>
        <SideSheet open={lessonsOpen} title="What the reviews taught" subtitle={`In ${project.name}.`} onClose={() => setLessonsOpen(false)}>
          {lessonsOpen && projectId && <VaultLessons projectId={projectId} onToast={onToast} />}
        </SideSheet>
        <SideSheet open={trashOpen} title="Deleted notes" subtitle="They stay here for 30 days." onClose={() => setTrashOpen(false)}>
          {trashOpen && projectId && <VaultTrash projectId={projectId} onRestore={putBack} />}
        </SideSheet>
        {gone && gone.ids.length > 0 && (
          <UndoBar name={gone.name} onUndo={() => void putBack(gone.ids)} onGone={forget} />
        )}
        <SideSheet open={checking} title="Check the notes" subtitle={toCheck === 0 ? 'Nothing is wrong.' : 'What the agents would read wrong, or not at all.'} onClose={() => setChecking(false)}>
          <div className="kp-care">
            {care.map((group) => (
              <details key={group.title} open={group.items.length <= 12}>
                <summary>
                  <b>{group.title}</b> <small>{group.items.length}</small>
                </summary>
                <p>{group.why}</p>
                <ul>
                  {group.items.slice(0, 200).map(({ id, detail }) => {
                    const item = notes.find((n) => n.id === id);
                    return (
                      item && (
                        <li key={`${id}-${detail ?? ''}`}>
                          <button type="button" onClick={() => { setChecking(false); open(id); }}>
                            <span>{noteName(item.title)}</span>
                            <small>{detail ? `to ${detail}` : vaultLabel(item)}</small>
                          </button>
                          <button type="button" aria-label={`Delete ${noteName(item.title)}`} title="Delete" onClick={() => void remove({ name: noteName(item.title), notes: [item] })}>
                            <Trash2 size={13} aria-hidden="true" />
                          </button>
                        </li>
                      )
                    );
                  })}
                </ul>
              </details>
            ))}
          </div>
        </SideSheet>
      </div>
    </WikiContext.Provider>
  );
}
