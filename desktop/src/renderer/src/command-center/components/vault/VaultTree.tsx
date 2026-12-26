// The file explorer of a Brain: one root per vault, folders from the titles, notes to drag around.
import { useEffect, useMemo, useRef, useState, type DragEvent, type MouseEvent, type ReactElement } from 'react';
import { ChevronRight, FilePlus, Folder as FolderIcon, MoreHorizontal } from 'lucide-react';
import type { BrainNoteRecord } from '../../../../../shared/brainNotes';
import { noteName } from '../../brainGraph';
import { folderTree, vaultOf, type Folder, type Vault } from '../../vaultModel';
import { cssColor, VAULT_COLORS } from './GraphPane';

/** What a menu of the tree is about: some notes, or a folder with everything inside it. */
export interface TreeTarget {
  name: string;
  notes: BrainNoteRecord[];
  folder?: { vault: Vault; path: string };
}

interface Props {
  vaults: Vault[];
  notes: BrainNoteRecord[];
  current?: string;
  unavailable: string[];
  onOpen: (id: string) => void;
  onNew: (vault: Vault, folder: string) => void;
  onMove: (note: BrainNoteRecord, title: string) => void;
  /** The notes chosen together, with Ctrl or Shift. */
  picked: ReadonlySet<string>;
  onPick: (ids: ReadonlySet<string>) => void;
  onMenu: (anchor: HTMLElement, target: TreeTarget) => void;
  onDelete: (target: TreeTarget) => void;
}

/** Every note of a folder, at any depth. */
export const notesIn = (folder: Folder): BrainNoteRecord[] => [...folder.notes, ...folder.folders.flatMap(notesIn)];

/** The rows that must be open for a note to be seen: its vault and every folder above it. */
function above(note: BrainNoteRecord): string[] {
  const vault = vaultOf(note);
  const folders = note.title.split('/').slice(0, -1).filter(Boolean);
  return [...(note.scope === 'agent' ? ['agents'] : []), vault, ...folders.map((_, i) => `${vault}/${folders.slice(0, i + 1).join('/')}/`)];
}

export function VaultTree({ vaults, notes, current, unavailable, onOpen, onNew, onMove, picked, onPick, onMenu, onDelete }: Props): ReactElement {
  const list = useRef<HTMLUListElement>(null);
  // Vaults with notes start open and folders closed: eight folders read better than five hundred notes.
  const [clicked, setClicked] = useState<ReadonlyMap<string, boolean>>(new Map());
  const inside = useMemo(() => {
    const byVault = new Map<string, BrainNoteRecord[]>();
    for (const note of notes) byVault.set(vaultOf(note), [...(byVault.get(vaultOf(note)) ?? []), note]);
    return new Map([...byVault].map(([id, own]) => [id, folderTree(own)]));
  }, [notes]);
  const filled = (vault: Vault): boolean => inside.has(vault.id);
  const agents = vaults.filter((vault) => vault.scope === 'agent');
  const isOpen = (key: string): boolean => clicked.get(key) ?? (key === 'agents' ? agents.some(filled) : inside.has(key));
  const toggle = (key: string): void => setClicked((all) => new Map(all).set(key, !isOpen(key)));

  // The open note is always in sight, wherever it was opened from.
  const shown = notes.find((note) => note.id === current);
  const path = shown && above(shown).join('\n');
  useEffect(() => {
    if (path) setClicked((all) => new Map([...all, ...path.split('\n').map((key) => [key, true] as const)]));
  }, [current, path]);
  useEffect(() => {
    list.current?.querySelector('.kp-files-note[aria-current]')?.scrollIntoView?.({ block: 'nearest' });
  }, [current, path]);

  /** A note dropped on a folder of its own vault moves there. */
  const drop = (vault: Vault, folder: string) => ({
    onDragOver: (e: DragEvent) => e.preventDefault(),
    onDrop: (e: DragEvent) => {
      e.preventDefault();
      e.stopPropagation();
      const note = notes.find((item) => item.id === e.dataTransfer.getData('text/note'));
      const title = note && `${folder}${noteName(note.title)}`;
      if (note && vaultOf(note) === vault.id && title !== note.title) onMove(note, title!);
    },
  });

  /** A menu on a chosen note is about all the chosen ones. */
  const targetOf = (note: BrainNoteRecord): TreeTarget => {
    const together = picked.has(note.id) && picked.size > 1 ? notes.filter((item) => picked.has(item.id)) : [note];
    return { name: together.length > 1 ? `${together.length} notes` : noteName(note.title), notes: together };
  };
  const last = useRef<string | null>(null);
  const click = (e: MouseEvent, id: string): void => {
    if (e.ctrlKey || e.metaKey) {
      const next = new Set(picked.size === 0 && current ? [current] : picked);
      if (!next.delete(id)) next.add(id);
      onPick(next);
    } else if (e.shiftKey) {
      // The rows in the order they are seen.
      const seen = [...(list.current?.querySelectorAll<HTMLElement>('[data-note]') ?? [])].map((el) => el.dataset.note!);
      const [from, to] = [seen.indexOf(last.current ?? current ?? id), seen.indexOf(id)].sort((a, b) => a - b) as [number, number];
      onPick(new Set(seen.slice(Math.max(0, from), to + 1)));
      return;
    } else {
      onPick(new Set());
      onOpen(id);
    }
    last.current = id;
  };

  const row = (vault: Vault, key: string, at: string, label: ReactElement, folder: Folder): ReactElement => (
    <li key={key} role="treeitem" aria-expanded={isOpen(key)} aria-selected={false}>
      <div
        className="kp-files-row"
        {...drop(vault, at)}
        onContextMenu={(e) => {
          e.preventDefault();
          onMenu(e.currentTarget, { name: at.split('/').filter(Boolean).pop() ?? vault.label, notes: notesIn(folder), folder: { vault, path: at } });
        }}
      >
        <button type="button" onClick={() => toggle(key)}>
          <ChevronRight size={13} aria-hidden="true" className="kp-files-arrow" />
          {label}
          <small>{folder.count}</small>
        </button>
        <button type="button" className="kp-files-new" aria-label={`New note in ${at || vault.label}`} title="New note here" onClick={() => onNew(vault, at)}>
          <FilePlus size={13} aria-hidden="true" />
        </button>
        <button
          type="button"
          className="kp-files-new kp-files-more"
          aria-label={`More about ${at || vault.label}`}
          title="More"
          aria-haspopup="menu"
          onClick={(e) => onMenu(e.currentTarget, { name: at.split('/').filter(Boolean).pop() ?? vault.label, notes: notesIn(folder), folder: { vault, path: at } })}
        >
          <MoreHorizontal size={13} aria-hidden="true" />
        </button>
      </div>
      {isOpen(key) && (
        <ul role="group">
          {folder.folders.map((sub) =>
            row(
              vault,
              `${vault.id}/${sub.path}`,
              sub.path,
              <>
                <FolderIcon size={13} aria-hidden="true" />
                <span title={sub.name}>{sub.name}</span>
              </>,
              sub,
            ),
          )}
          {folder.notes.map((note) => (
            <li key={note.id} role="treeitem" aria-selected={note.id === current || picked.has(note.id)}>
              <div
                className="kp-files-row"
                onContextMenu={(e) => {
                  e.preventDefault();
                  onMenu(e.currentTarget, targetOf(note));
                }}
              >
                <button
                  type="button"
                  className="kp-files-note"
                  data-note={note.id}
                  aria-current={note.id === current || undefined}
                  draggable
                  onDragStart={(e) => e.dataTransfer.setData('text/note', note.id)}
                  onClick={(e) => click(e, note.id)}
                  onKeyDown={(e) => {
                    if (e.key !== 'Delete') return;
                    e.preventDefault();
                    onDelete(targetOf(note));
                  }}
                  title={note.title}
                >
                  <span>{noteName(note.title)}</span>
                  {note.status === 'active' && <i title="Agents read this note" />}
                </button>
                <button type="button" className="kp-files-new kp-files-more" aria-label={`More about ${noteName(note.title)}`} title="More" aria-haspopup="menu" onClick={(e) => onMenu(e.currentTarget, targetOf(note))}>
                  <MoreHorizontal size={13} aria-hidden="true" />
                </button>
              </div>
            </li>
          ))}
        </ul>
      )}
    </li>
  );

  /** A vault with no notes is one quiet row: its name and how to start it. */
  const root = (vault: Vault): ReactElement => {
    const folder = inside.get(vault.id);
    const name = (
      <>
        <b style={{ background: cssColor(VAULT_COLORS[vault.scope]) }} />
        <strong>{vault.label}</strong>
      </>
    );
    if (folder) return row(vault, vault.id, '', name, folder);
    const unreadable = unavailable.includes(vault.scope);
    return (
      <li key={vault.id} role="treeitem" aria-selected={false} className="is-empty">
        <button type="button" className="kp-files-note" disabled={unreadable} title={`Write the first note of ${vault.label}`} onClick={() => onNew(vault, '')}>
          {name}
          <small>{unreadable ? 'unreadable' : 'Add a note'}</small>
        </button>
      </li>
    );
  };

  const shared = vaults.filter((vault) => vault.scope !== 'agent');
  return (
    <ul ref={list} className="kp-files" role="tree" aria-label="Vaults">
      {shared.filter(filled).map(root)}
      {shared.filter((vault) => !filled(vault)).map(root)}
      {agents.length > 0 && (
        <li role="treeitem" aria-expanded={isOpen('agents')} aria-selected={false}>
          <div className="kp-files-row">
            <button type="button" onClick={() => toggle('agents')}>
              <ChevronRight size={13} aria-hidden="true" className="kp-files-arrow" />
              <b style={{ background: cssColor(VAULT_COLORS.agent) }} />
              <strong>Agents</strong>
              <small>{agents.length}</small>
            </button>
          </div>
          {isOpen('agents') && <ul role="group">{[...agents.filter(filled), ...agents.filter((vault) => !filled(vault))].map(root)}</ul>}
        </li>
      )}
    </ul>
  );
}
