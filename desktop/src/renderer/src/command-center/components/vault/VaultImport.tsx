// Brings a folder of Markdown files, such as an Obsidian vault, into one vault of the Brain.
import { useRef, useState, type ChangeEvent, type ReactElement } from 'react';
import { FolderInput } from 'lucide-react';
import { api } from '../../apiClient';
import { importSummary, planImport, type PickedFile } from '../../vaultImport';
import type { BrainNoteRecord } from '../../../../../shared/brainNotes';
import { vaultOf, type Vault } from '../../vaultModel';

interface Props {
  projectId: string;
  vaults: Vault[];
  notes: BrainNoteRecord[];
  onDone: () => Promise<void>;
  onToast: (message: string) => void;
}

const FOLDER_PICKER = { webkitdirectory: '', directory: '' } as Record<string, string>;

export function VaultImport({ projectId, vaults, notes, onDone, onToast }: Props): ReactElement | null {
  const input = useRef<HTMLInputElement | null>(null);
  const [target, setTarget] = useState('');
  const [progress, setProgress] = useState('');
  const [keepRoot, setKeepRoot] = useState(false);
  const destination = vaults.find((v) => v.id === target) ?? vaults.find((v) => v.scope === 'owner') ?? vaults[0];
  if (!destination) return null;

  async function run(event: ChangeEvent<HTMLInputElement>): Promise<void> {
    const picked = Array.from(event.target.files ?? []);
    event.target.value = '';
    if (picked.length === 0 || !destination) return;
    const readable = (path: string): boolean => /\.md$/i.test(path) && !path.split('/').some((part) => part.startsWith('.'));
    const files: PickedFile[] = [];
    for (const file of picked) {
      const path = (file as File & { webkitRelativePath?: string }).webkitRelativePath || file.name;
      files.push({ path, text: readable(path) ? await file.text() : '' });
    }
    const existing = new Set(notes.filter((n) => vaultOf(n) === destination.id).map((n) => n.title));
    const plan = planImport(files, existing, keepRoot);
    let done = 0;
    let failed = 0;
    let streak = 0;
    for (const planned of plan.notes) {
      setProgress(`Importing ${done + failed + 1} of ${plan.notes.length}…`);
      try {
        await api.createBrainNote(projectId, {
          scope: destination.scope,
          agentId: destination.agentId,
          kind: 'context',
          title: planned.title,
          content: planned.content,
        });
        done += 1;
        streak = 0;
      } catch {
        failed += 1;
        streak += 1;
        if (streak >= 5) break;
      }
    }
    setProgress('');
    onToast(importSummary(done, plan, failed));
    await onDone();
  }

  return (
    <div className="kp-vault-import">
      <label>
        <span>Into</span>
        <select className="cc-input" aria-label="Import into" value={destination.id} onChange={(e) => setTarget(e.target.value)}>
          {vaults.map((v) => (
            <option key={v.id} value={v.id}>
              {v.label}
            </option>
          ))}
        </select>
      </label>
      <label className="kp-vault-import-check">
        <input type="checkbox" checked={keepRoot} onChange={(e) => setKeepRoot(e.target.checked)} />
        <span>Keep the folder's name as a top folder</span>
      </label>
      <input ref={input} type="file" multiple hidden aria-label="Folder of Markdown notes" {...FOLDER_PICKER} onChange={(e) => void run(e)} />
      <button type="button" className="cc-btn" disabled={Boolean(progress)} onClick={() => input.current?.click()}>
        <FolderInput size={14} aria-hidden="true" /> Choose a folder
      </button>
      <small role="status">{progress}</small>
      <small>Markdown files only. Hidden folders such as .obsidian are left out, and importing again adds only what is new.</small>
    </div>
  );
}
