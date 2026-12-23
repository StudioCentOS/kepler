// The Brain as a folder of Markdown files that Obsidian opens: one folder for each vault, links as they are.
import type { BrainNoteRecord } from '../../../shared/brainNotes';
import { vaultOf, type Vault } from './vaultModel';

export interface NoteFile {
  path: string[];
  text: string;
}

/** A name every system accepts. Characters that a disk or a link refuses become a dash. */
const safe = (part: string): string =>
  part.replace(/[\u0000-\u001f<>:"\\|?*#^[\]]/g, '-').replace(/^\.+|[. ]+$/g, '').slice(0, 120) || 'Untitled';

export function vaultFiles(notes: BrainNoteRecord[], vaults: Vault[]): NoteFile[] {
  const taken = new Set<string>();
  return notes.map((note) => {
    const label = vaults.find((vault) => vault.id === vaultOf(note))?.label ?? 'Other';
    const parts = note.title.split('/').map((part) => part.trim()).filter(Boolean);
    const folder = [label, ...parts.slice(0, -1)].map(safe);
    const name = safe(parts[parts.length - 1] ?? '');
    let path = [...folder, `${name}.md`];
    // Some disks do not tell capital letters apart.
    for (let i = 2; taken.has(path.join('/').toLowerCase()); i += 1) path = [...folder, `${name} ${i}.md`];
    taken.add(path.join('/').toLowerCase());
    const tags = note.tags.length > 0 ? `---\ntags: ${JSON.stringify(note.tags)}\n---\n` : '';
    return { path, text: tags && !note.content.startsWith('---\n') ? tags + note.content : note.content };
  });
}

export interface WritableFolder {
  getDirectoryHandle: (name: string, options: { create: boolean }) => Promise<WritableFolder>;
  getFileHandle: (name: string, options: { create: boolean }) => Promise<{ createWritable: () => Promise<{ write: (text: string) => Promise<void>; close: () => Promise<void> }> }>;
}

export async function writeFiles(root: WritableFolder, files: NoteFile[]): Promise<void> {
  for (const { path, text } of files) {
    let folder = root;
    for (const part of path.slice(0, -1)) folder = await folder.getDirectoryHandle(part, { create: true });
    const file = await (await folder.getFileHandle(path[path.length - 1]!, { create: true })).createWritable();
    await file.write(text);
    await file.close();
  }
}

type Picker = (options: { id: string; mode: 'readwrite' }) => Promise<WritableFolder>;
const picker = (): Picker | undefined => (window as unknown as { showDirectoryPicker?: Picker }).showDirectoryPicker?.bind(window);

export const canSaveFolder = (): boolean => Boolean(picker());

/** Saves into a new folder of its own, so nothing that is there gets written over. `null` when the person closed the picker. */
export async function saveVault(project: string, notes: BrainNoteRecord[], vaults: Vault[], now = new Date()): Promise<string | null> {
  const pick = picker();
  if (!pick) throw new Error('This browser cannot save a folder. Use Chrome, Edge or the Kepler app.');
  let root: WritableFolder;
  try {
    root = await pick({ id: 'kepler-brain', mode: 'readwrite' });
  } catch (cause) {
    if (cause instanceof DOMException && cause.name === 'AbortError') return null;
    throw cause;
  }
  const name = safe(`${project} Brain ${now.toISOString().slice(0, 19).replace('T', ' ')}`);
  await writeFiles(await root.getDirectoryHandle(name, { create: true }), vaultFiles(notes, vaults));
  return name;
}
