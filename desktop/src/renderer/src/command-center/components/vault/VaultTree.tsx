// The file explorer of a Brain: one root per vault, folders from the titles, notes to drag around.
import { useEffect, useMemo, useRef, useState, type DragEvent, type ReactElement } from 'react';
import { ChevronRight, FilePlus, Folder as FolderIcon } from 'lucide-react';
import type { BrainNoteRecord } from '../../../../../shared/brainNotes';
import { noteName } from '../../brainGraph';
import { folderTree, vaultOf, type Folder, type Vault } from '../../vaultModel';
import { VAULT_COLORS } from './GraphPane';

interface Props {
  vaults: Vault[];
  notes: BrainNoteRecord[];
  current?: string;
  unavailable: string[];
  onOpen: (id: string) => void;
  onNew: (vault: Vault, folder: string) => void;
  onMove: (note: BrainNoteRecord, title: string) => void;
}

/** The rows that must be open for a note to be seen: its vault and every folder above it. */
function above(note: BrainNoteRecord): string[] {
  const vault = vaultOf(note);
  const folders = note.title.split('/').slice(0, -1).filter(Boolean);
  return [...(note.scope === 'agent' ? ['agents'] : []), vault, ...folders.map((_, i) => `${vault}/${folders.slice(0, i + 1).join('/')}/`)];
}

export function VaultTree({ vaults, notes, current, unavailable, onOpen, onNew, onMove }: Props): ReactElement {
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

  const row = (vault: Vault, key: string, at: string, label: ReactElement, folder: Folder): ReactElement => (
    <li key={key} role="treeitem" aria-expanded={isOpen(key)} aria-selected={false}>
      <div className="kp-files-row" {...drop(vault, at)}>
        <button type="button" onClick={() => toggle(key)}>
          <ChevronRight size={13} aria-hidden="true" className="kp-files-arrow" />
          {label}
          <small>{folder.count}</small>
        </button>
        <button type="button" className="kp-files-new" aria-label={`New note in ${at || vault.label}`} title="New note here" onClick={() => onNew(vault, at)}>
          <FilePlus size={13} aria-hidden="true" />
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
            <li key={note.id} role="treeitem" aria-selected={note.id === current}>
              <button
                type="button"
                className="kp-files-note"
                aria-current={note.id === current || undefined}
                draggable
                onDragStart={(e) => e.dataTransfer.setData('text/note', note.id)}
                onClick={() => onOpen(note.id)}
                title={note.title}
              >
                <span>{noteName(note.title)}</span>
                {note.status === 'active' && <i title="Agents read this note" />}
              </button>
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
        <b style={{ background: VAULT_COLORS[vault.scope] }} />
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
              <b style={{ background: VAULT_COLORS.agent }} />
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
