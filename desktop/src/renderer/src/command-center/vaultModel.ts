// A Brain seen as vaults of notes: folders from the slashes in a title, blocks to edit one at a
// time, headings, and who links to whom.
import type { BrainNoteRecord, BrainNotesView } from '../../../shared/brainNotes';
import { brainLinks, linksOf, linkTarget, noteMeant, noteName, notesNamed, wikiLinks } from './brainGraph';
import { withAdjacency, type GraphData, type GraphLink, type GraphNode } from './forceGraph';

export interface Vault {
  id: string;
  label: string;
  scope: BrainNoteRecord['scope'];
  agentId?: string;
}

/** The vaults of one project: its own, its team's, one per agent, and the owner's. */
export function vaultsOf(data: BrainNotesView, projectName: string): Vault[] {
  return [
    { id: 'project', label: projectName, scope: 'project' },
    ...(data.teamId ? [{ id: 'team', label: 'Team', scope: 'team' as const }] : []),
    ...data.agents.map((agent) => ({ id: `agent:${agent.id}`, label: agent.name, scope: 'agent' as const, agentId: agent.id })),
    ...(data.ownerVisible ? [{ id: 'owner', label: 'Yours', scope: 'owner' as const }] : []),
  ];
}

export const vaultOf = (note: Pick<BrainNoteRecord, 'scope' | 'scopeId'>): string => (note.scope === 'agent' ? `agent:${note.scopeId}` : note.scope);

export interface Folder {
  name: string;
  path: string;
  folders: Folder[];
  notes: BrainNoteRecord[];
  /** Notes in it and in the folders inside. */
  count: number;
}

/** `area/sub/Name` puts a note in folders, without the store knowing about folders. */
export function folderTree(notes: BrainNoteRecord[]): Folder {
  const root: Folder = { name: '', path: '', folders: [], notes: [], count: notes.length };
  for (const note of notes) {
    let folder = root;
    for (const part of note.title.split('/').slice(0, -1).filter(Boolean)) {
      let next = folder.folders.find((f) => f.name === part);
      if (!next) folder.folders.push((next = { name: part, path: `${folder.path}${part}/`, folders: [], notes: [], count: 0 }));
      folder = next;
      folder.count += 1;
    }
    folder.notes.push(note);
  }
  const sort = (folder: Folder): Folder => {
    folder.folders.sort((a, b) => a.name.localeCompare(b.name)).forEach(sort);
    folder.notes.sort((a, b) => noteName(a.title).localeCompare(noteName(b.title)));
    return folder;
  };
  return sort(root);
}

/** The properties an Obsidian note opens with, between two dashed lines. */
export function frontMatter(content: string): { end: number; lines: number; rows: Array<[string, string]> } | null {
  const match = /^---[ \t]*\n([\s\S]*?)\n---[ \t]*(?=\n|$)/.exec(content);
  if (!match) return null;
  const rows: Array<[string, string]> = [];
  for (const line of match[1]!.split('\n')) {
    const pair = /^([^\s:#-][^:]*):\s*(.*)$/.exec(line);
    const plain = (text: string): string => text.trim().replace(/^\[(.*)\]$/, '$1').replace(/^(["'])(.*)\1$/, '$2');
    if (pair) rows.push([pair[1]!.trim(), plain(pair[2]!)]);
    else if (!line.trim()) continue;
    else if (rows.length && /^\s*-?\s+|^- /.test(line)) {
      const last = rows[rows.length - 1]!;
      last[1] = [last[1], plain(line.trim().replace(/^- /, ''))].filter(Boolean).join(', ');
    } else return null;
  }
  return rows.length ? { end: match[0].length, lines: match[0].split('\n').length, rows } : null;
}

/** The headings of a note, for its outline. Lines inside fenced code are not headings. */
export function headings(content: string): Array<{ level: number; text: string; line: number }> {
  let fenced = false;
  const above = frontMatter(content)?.lines ?? 0;
  return content.split('\n').flatMap((line, index) => {
    if (line.trimStart().startsWith('```')) fenced = !fenced;
    const match = fenced || index < above ? null : /^(#{1,6})\s+(.+)/.exec(line);
    return match ? [{ level: match[1]!.length, text: match[2]!.trim(), line: index + 1 }] : [];
  });
}

/** The note `[[title]]` means when written in a vault: the same vault wins, then any. */
export function findNote(notes: BrainNoteRecord[], title: string, vault: string): BrainNoteRecord | undefined {
  const matches = notesNamed(notes, linkTarget(title));
  return matches.find((note) => vaultOf(note) === vault) ?? matches[0];
}

/** The notes that point at this one, with the line where they do. */
export function backlinks(notes: BrainNoteRecord[], target: BrainNoteRecord): Array<{ note: BrainNoteRecord; line: string }> {
  return notes.flatMap((note) => {
    const points = (title: string): boolean => findNote(notes, title, vaultOf(note))?.id === target.id;
    if (note.id === target.id || !linksOf(note).some(points)) return [];
    const line = note.content.split('\n').find((text) => wikiLinks(text).some(points)) ?? '';
    return [{ note, line: line.trim().slice(0, 160) }];
  });
}

/** Where a Brain opens: what was read last, a page made to start from, the project's own first note. */
export function firstNote(notes: BrainNoteRecord[], last?: string | null): BrainNoteRecord | undefined {
  const read = last ? notes.find((note) => note.id === last) : undefined;
  if (read) return read;
  const own = notes.filter((note) => note.scope === 'project');
  const among = own.length ? own : notes;
  for (const name of ['home', 'index', 'readme', 'start here']) {
    const start = among.filter((note) => noteName(note.title).toLowerCase() === name).sort((a, b) => a.title.split('/').length - b.title.split('/').length)[0];
    if (start) return start;
  }
  return among[0];
}

/** What a dot of the graph belongs to: the top folder of its note, or its vault when it is in none. */
export const groupOf = (note: BrainNoteRecord): string => (note.title.includes('/') ? note.title.split('/').find(Boolean)! : `:${note.scope}`);

/** Notes and the links between them. Links to notes not written yet show as their own dots, if asked. */
export function noteGraph(notes: BrainNoteRecord[], { around, missing = false }: { around?: string; missing?: boolean } = {}): GraphData {
  const nodes: GraphNode[] = notes.map((note) => ({ id: note.id, label: noteName(note.title), kind: groupOf(note), degree: 0 }));
  const index = new Map(nodes.map((node, i) => [node.id, i]));
  const links: GraphLink[] = brainLinks(notes).map((link) => ({ source: index.get(link.from)!, target: index.get(link.to)!, viaTag: false }));
  for (const note of missing ? notes : []) {
    for (const title of linksOf(note)) {
      if (notesNamed(notes, title).length) continue;
      const id = `missing:${title.toLowerCase()}`;
      if (!index.has(id)) {
        index.set(id, nodes.length);
        nodes.push({ id, label: title, kind: 'missing', degree: 0 });
      }
      links.push({ source: index.get(note.id)!, target: index.get(id)!, viaTag: true });
    }
  }
  const full = withAdjacency(nodes, links);
  if (around === undefined) return full;
  // The local graph: one note and what it touches.
  const centre = index.get(around);
  if (centre === undefined) return withAdjacency([], []);
  return part(full, new Set([centre, ...(full.adjacency[centre] ?? [])]));
}

function part(graph: GraphData, keep: ReadonlySet<number>): GraphData {
  const at = new Map([...keep].map((old, i) => [old, i]));
  return withAdjacency(
    [...keep].map((old) => graph.nodes[old]!),
    graph.links.filter((link) => at.has(link.source) && at.has(link.target)).map((link) => ({ ...link, source: at.get(link.source)!, target: at.get(link.target)! })),
  );
}

/** The graph without the dots that touch nothing. */
export const linkedOnly = (graph: GraphData): GraphData => part(graph, new Set(graph.nodes.flatMap((node, i) => (node.degree ? [i] : []))));

/**
 * The text of a note after another one took the name `to`. Every link keeps meaning what it meant: the
 * ones to the renamed note follow it, and the ones to a note that now shares its name get a longer path.
 */
export function renameLinks(note: BrainNoteRecord, notes: readonly BrainNoteRecord[], after: readonly BrainNoteRecord[], renamed: BrainNoteRecord, to: string): string {
  const old = renamed.title.toLowerCase();
  const written = (raw: string): string | null => {
    const target = linkTarget(raw);
    const meant = target && noteMeant(notes, note, target);
    if (!meant) return null;
    const ending = (title: string): boolean => title === target.toLowerCase() || title.endsWith(`/${target.toLowerCase()}`);
    const still = noteMeant(after, note, target)?.id === meant.id;
    if (meant.id === renamed.id) {
      if (!ending(old) || (still && ending(to.toLowerCase()))) return null;
    } else if (still) return null;
    // The shortest ending of its path that means this note and no other.
    const parts = (meant.id === renamed.id ? to : meant.title).split('/').filter(Boolean);
    for (let from = parts.length - 1; from > 0; from -= 1) {
      const short = parts.slice(from).join('/');
      if (noteMeant(after, note, short)?.id === meant.id && notesNamed(after, short).filter((other) => other.id !== note.id).length === 1) return short;
    }
    return parts.join('/');
  };
  return note.content
    .split(/(```[\s\S]*?```|`[^`\n]*`)/)
    .map((text, i) =>
      i % 2
        ? text
        : text
            .replace(/\[\[([^\]|#\n]+?)(#[^\]|\n]*?)?(\\?\|[^\]\n]+)?\]\]/g, (whole, target: string, heading = '', alias = '') => {
              const next = written(target);
              return next === null ? whole : `[[${next}${heading}${alias}]]`;
            })
            .replace(/\]\((?!\w+:)([^)\s#]+\.md)(#[^)]*)?\)/gi, (whole, target: string, heading = '') => {
              const next = written(target);
              return next === null ? whole : `](${next.split('/').map(encodeURIComponent).join('/')}.md${heading})`;
            }),
    )
    .join('');
}

/** What each note has to say after a rename, only the ones that change. */
export function afterRename(notes: readonly BrainNoteRecord[], renamed: BrainNoteRecord, to: string): Array<{ note: BrainNoteRecord; content: string }> {
  const after = notes.map((note) => (note.id === renamed.id ? { ...note, title: to } : note));
  return notes.flatMap((note) => {
    const content = renameLinks(note, notes, after, renamed, to);
    return content === note.content ? [] : [{ note, content }];
  });
}
