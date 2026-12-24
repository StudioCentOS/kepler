// The deleted notes of a project: each one comes back where it was, for thirty days.
import { useEffect, useState, type ReactElement } from 'react';
import { RotateCcw } from 'lucide-react';
import type { BrainNoteRecord } from '../../../../../shared/brainNotes';
import { api } from '../../apiClient';
import { noteName } from '../../brainGraph';

const KEPT_DAYS = 30;

/** How long a note deleted then can still come back. */
export function daysLeft(deletedAt: string, now = Date.now()): string {
  const days = Math.max(1, Math.ceil(KEPT_DAYS - (now - Date.parse(deletedAt)) / 86_400_000));
  return days === 1 ? 'last day' : `${days} days left`;
}

export function VaultTrash({ projectId, onRestore }: { projectId: string; onRestore: (ids: string[]) => Promise<boolean> }): ReactElement {
  const [notes, setNotes] = useState<BrainNoteRecord[] | null>(null);
  const [failed, setFailed] = useState('');
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let live = true;
    api.getBrainNotes(projectId, true).then(
      (view) => live && setNotes([...view.notes].sort((a, b) => b.updatedAt.localeCompare(a.updatedAt))),
      (cause: unknown) => live && setFailed(cause instanceof Error ? cause.message : 'The trash did not open.'),
    );
    return () => { live = false; };
  }, [projectId]);

  const restore = async (ids: string[]): Promise<void> => {
    setBusy(true);
    if (await onRestore(ids)) setNotes((all) => all && all.filter((note) => !ids.includes(note.id)));
    setBusy(false);
  };

  if (failed) return <p role="alert">{failed}</p>;
  if (!notes) return <p aria-busy="true">Loading…</p>;
  if (notes.length === 0) return <p>Nothing here. A deleted note waits 30 days before it leaves.</p>;
  return (
    <div className="kp-trash">
      {notes.length > 1 && (
        <button type="button" className="kp-vault-btn" disabled={busy} onClick={() => void restore(notes.map((note) => note.id))}>
          Put back all {notes.length}
        </button>
      )}
      <ul>
        {notes.map((note) => (
          <li key={note.id}>
            <span>
              <b>{noteName(note.title)}</b>
              <small>{[note.title.split('/').slice(0, -1).join(' / '), daysLeft(note.updatedAt)].filter(Boolean).join(' · ')}</small>
            </span>
            <button type="button" className="kp-vault-btn" disabled={busy} aria-label={`Put back ${noteName(note.title)}`} onClick={() => void restore([note.id])}>
              <RotateCcw size={13} aria-hidden="true" /> Put back
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}
