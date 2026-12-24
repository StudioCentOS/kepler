// What was just deleted, and one press to take it back.
import { useEffect, type ReactElement } from 'react';
import './undoBar.css';

export function UndoBar({ name, onUndo, onGone }: { name: string; onUndo: () => void; onGone: () => void }): ReactElement {
  useEffect(() => {
    const timer = setTimeout(onGone, 12_000);
    return () => clearTimeout(timer);
  }, [name, onGone]);
  return (
    <div className="kp-undo" role="status">
      <span>Deleted <b>{name}</b></span>
      <button type="button" onClick={onUndo}>Undo</button>
    </div>
  );
}
