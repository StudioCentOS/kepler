// The Brain of a project as a vault: files on the left, notes in tabs, what connects on the right.
import { useCallback, useEffect, useMemo, useRef, useState, type ReactElement, lazy, Suspense } from 'react';
import { Code2, FilePlus, Network, PanelLeft, PanelRight, Search, Trash2, X } from 'lucide-react';
import type { Project } from '../../../../shared/commandCenter';
import type { BrainNoteRecord, BrainNoteScope, BrainNotesView } from '../../../../shared/brainNotes';
import { api } from '../apiClient';
import { brainCare } from '../brainCare';
import { saveVault } from '../vaultExport';
import { SideSheet } from '../components/UiStates';
import { brainHealth, brainLinks, noteName, wikiLinks } from '../brainGraph';
import { MarkdownView, WikiContext, type Wiki } from '../MarkdownView';
import { backlinks, findNote, headings, noteGraph, renameLinks, vaultOf, vaultsOf, type Vault } from '../vaultModel';
import { GraphPane, VAULT_COLORS } from '../components/vault/GraphPane';
import { Switcher } from '../components/vault/Switcher';
import { VaultTree } from '../components/vault/VaultTree';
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
  const [left, setLeft] = useState(() => window.innerWidth > 760);
  // Closed until asked for: beside the right panel it squeezed the note to one word a line.
  const [right, setRight] = useState(false);
  const [naming, setNaming] = useState('');
  const [sure, setSure] = useState(false);
  const [hidden, setHidden] = useState<string[]>([]);

  useEffect(() => setChosen(''), [activeProjectId]);

  const load = useCallback(async (): Promise<void> => {
    if (!projectId) return;
    setError('');
    try {
      setData(await api.getBrainNotes(projectId));
    } catch (cause) {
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
    void load();
  }, [load]);

  const notes = useMemo(() => data?.notes ?? [], [data]);
  const vaults = useMemo(() => (data && project ? vaultsOf(data, project.name) : []), [data, project]);
  const links = useMemo(() => brainLinks(notes), [notes]);
  const note = notes.find((n) => n.id === active);
  const names = useMemo(() => [...new Set(notes.map((n) => noteName(n.title)))].sort(), [notes]);
  const whole = useMemo(() => noteGraph(notes.filter((n) => !hidden.includes(n.scope))), [notes, hidden]);
  const near = useMemo(() => (note ? noteGraph(notes, note.id) : null), [notes, note]);
  const health = useMemo(() => brainHealth(notes, links), [notes, links]);
  const care = useMemo(() => brainCare(notes), [notes]);
  const toCheck = care.reduce((sum, group) => sum + group.items.length, 0);

  const open = useCallback((id: string): void => {
    setTabs((all) => (all.includes(id) ? all : [...all, id]));
    setActive(id);
    setSure(false);
    setJump(null);
    if (window.innerWidth <= 760) setLeft(false);
  }, []);
  const shut = (id: string): void => {
    const rest = tabs.filter((t) => t !== id);
    setTabs(rest.length ? rest : [GRAPH]);
    if (active === id) setActive(rest[rest.length - 1] ?? GRAPH);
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
    const linked = backlinks(notes, target);
    await change(target, { title: next });
    for (const { note: other } of linked) {
      const content = renameLinks(other.content, target.title, next);
      if (content !== other.content) await change(other, { content });
    }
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
    return {
      exists: (target) => Boolean(findNote(notes, target, vault)),
      open: (target) => {
        const found = findNote(notes, target, vault);
        if (found) open(found.id);
        else if (here) void create(here, target);
      },
    };
  }, [notes, note, here, open]); // eslint-disable-line react-hooks/exhaustive-deps

  // A Brain opens on something to read: the project's first note, or any. The graph is one click away.
  useEffect(() => {
    if (!data || !projectId || greeted.current === projectId) return;
    greeted.current = projectId;
    // A phone shows the list first: opening a note there would hide it.
    if (focus || window.innerWidth <= 760) return;
    const first = data.notes.find((n) => n.scope === 'project') ?? data.notes[0];
    if (first) open(first.id);
  }, [data, projectId, focus, open]);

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
  const needle = query.trim().toLowerCase();
  const results = needle ? notes.filter((n) => `${n.title}\n${n.content}\n${n.tags.map((t) => `#${t}`).join(' ')}`.toLowerCase().includes(needle)) : [];
  const outgoing = note ? wikiLinks(note.content) : [];
  const incoming = note ? backlinks(notes, note) : [];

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
            <select className="cc-input" aria-label="Project vaults" value={project.id} onChange={(e) => setChosen(e.target.value)}>
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
            <label className="kp-vault-search">
              <Search size={13} aria-hidden="true" />
              <input type="search" aria-label="Search notes" placeholder="Search text or #tag" value={query} onChange={(e) => setQuery(e.target.value)} />
            </label>
            {projectId && (
              <details className="kp-vault-import-toggle" open={importing} onToggle={(e) => setImporting(e.currentTarget.open)}>
                <summary>Import a folder</summary>
                {importing && (
                  <Suspense fallback={null}>
                    <VaultImport projectId={projectId} vaults={vaults} notes={notes} onDone={load} onToast={onToast} />
                  </Suspense>
                )}
              </details>
            )}
            {notes.length > 0 && (
              <button type="button" className="kp-vault-line" onClick={save}>
                Save as a folder for Obsidian
              </button>
            )}
            {notes.length > 0 && (
              <button type="button" className="kp-vault-line" onClick={() => setChecking(true)}>
                Check the notes <small>{toCheck === 0 ? 'all good' : toCheck}</small>
              </button>
            )}
            {needle ? (
              <ul className="kp-vault-results">
                {results.length === 0 && <li>Nothing found.</li>}
                {results.map((n) => (
                  <li key={n.id}>
                    <button type="button" onClick={() => open(n.id)}>
                      <b>{noteName(n.title)}</b>
                      <small>{vaultLabel(n)}</small>
                      <span>{n.content.split('\n').find((line) => line.toLowerCase().includes(needle))?.slice(0, 120)}</span>
                    </button>
                  </li>
                ))}
              </ul>
            ) : (
              <VaultTree vaults={vaults} notes={notes} current={note?.id} unavailable={data.unavailable} onOpen={open} onNew={blank} onMove={(target, title) => void rename(target, title)} />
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
                    <button type="button" role="tab" aria-selected={id === active} onClick={() => setActive(id)}>
                      {item ? noteName(item.title) : 'Graph'}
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
            <button type="button" aria-label="Open or create a note" title="Open or create (Ctrl+O)" onClick={() => setSwitching(true)}>
              <FilePlus size={15} aria-hidden="true" />
            </button>
            <button type="button" aria-label="Graph" title="Graph (Ctrl+G)" onClick={() => open(GRAPH)}>
              <Network size={15} aria-hidden="true" />
            </button>
            {note && (
              <>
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
                {note.title.includes('/') && ` / ${note.title.split('/').slice(0, -1).join(' / ')}`}
              </p>
              <input
                key={note.title}
                className="kp-note-title"
                aria-label="Note name"
                title="A slash puts the note in a folder"
                autoFocus={naming === note.id}
                onFocus={(e) => naming === note.id && e.currentTarget.select()}
                maxLength={200}
                defaultValue={note.title}
                onBlur={(e) => {
                  setNaming('');
                  void rename(note, e.currentTarget.value);
                }}
                onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
              />
              <Suspense fallback={<div className="kp-md" aria-busy="true" />}>
                <NoteEditor content={note.content} names={names} wiki={wiki} source={source} jump={jump} onSave={(content) => void change(note, { content })} />
              </Suspense>
            </article>
          ) : (
            <div className="kp-vault-graph">
              <div className="kp-vault-filters">
                {(['project', 'team', 'agent', 'owner'] as const)
                  .filter((scope) => vaults.some((v) => v.scope === scope))
                  .map((scope) => (
                    <button key={scope} type="button" aria-pressed={!hidden.includes(scope)} onClick={() => setHidden((all) => (all.includes(scope) ? all.filter((s) => s !== scope) : [...all, scope]))}>
                      <i style={{ background: VAULT_COLORS[scope] }} />
                      {scope === 'owner' ? 'Yours' : scope}
                    </button>
                  ))}
                <span>
                  {notes.length} notes · {links.length} links · {health.orphans.length} unlinked · {health.missing} not written
                </span>
              </div>
              <GraphPane
                graph={whole}
                query={query}
                onOpen={(node) => {
                  if (node.kind !== 'missing') open(node.id);
                  else if (vaults[0]) void create(vaults[0], node.label);
                }}
              />
              {notes.length === 0 && vaults[0] && (
                <div className="kp-vault-hint">
                  <h2>No notes yet</h2>
                  <p>What you write here is what the agents of {project.name} read before they work: rules, decisions, how things are done.</p>
                  <div>
                    <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => blank(vaults[0]!, '')}>Write the first note</button>
                    {projectId && (
                      <button type="button" className="cc-btn cc-btn-sm" onClick={() => { setLeft(true); setImporting(true); }}>Import a folder</button>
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
              {note.kind} · version {note.version}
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

            {headings(note.content).length > 0 && (
              <>
                <h3>Outline</h3>
                {headings(note.content).map((h) => (
                  <button key={h.line} type="button" style={{ paddingLeft: 6 + (h.level - 1) * 10 }} onClick={() => setJump({ line: h.line, at: Date.now() })}>
                    {h.text}
                  </button>
                ))}
              </>
            )}
            <h3>Backlinks {incoming.length}</h3>
            {incoming.map(({ note: other, line }) => (
              <button key={other.id} type="button" onClick={() => open(other.id)}>
                <b>{noteName(other.title)}</b>
                <span>{line}</span>
              </button>
            ))}
            <h3>Links {outgoing.length}</h3>
            {outgoing.length > 0 && <MarkdownView markdown={outgoing.map((title) => `- [${title}](#wiki=${encodeURIComponent(title)})`).join('\n')} />}
            <h3>Local graph</h3>
            {near && (
              <GraphPane
                compact
                graph={near}
                current={note.id}
                onOpen={(node) => (node.kind === 'missing' ? wiki.open(node.label) : open(node.id))}
              />
            )}
            <button
              type="button"
              className="kp-vault-delete"
              onBlur={() => setSure(false)}
              onClick={() => {
                if (!sure) return setSure(true);
                shut(note.id);
                setData((view) => view && { ...view, notes: view.notes.filter((n) => n.id !== note.id) });
                api.updateBrainNote(project.id, note.id, { status: 'archived' }).catch((cause: unknown) => {
                  onToast(reason(cause, 'The note was not deleted.'));
                  void load();
                });
              }}
            >
              <Trash2 size={13} aria-hidden="true" /> {sure ? 'Click again to delete' : 'Delete note'}
            </button>
          </aside>
        )}

        {switching && (
          <Switcher notes={notes} vaultLabel={vaultLabel} onOpen={open} onCreate={(title) => here && void create(here, title)} onClose={() => setSwitching(false)} />
        )}
        <SideSheet open={checking} title="Check the notes" subtitle={toCheck === 0 ? 'Nothing needs a hand.' : 'What the agents would read wrong, or not at all.'} onClose={() => setChecking(false)}>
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
