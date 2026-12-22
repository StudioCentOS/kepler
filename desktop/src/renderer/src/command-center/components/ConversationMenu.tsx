import { useEffect, useRef, useState, type ReactElement } from 'react';
import { MoreVertical, Pencil, Pin, Trash2 } from 'lucide-react';

/** Deletes on the second press: a conversation does not come back. */
export function DeleteItem({ onDelete }: { onDelete: () => void }): ReactElement {
  const [armed, setArmed] = useState(false);
  return (
    <button type="button" role="menuitem" className="danger" onClick={() => (armed ? onDelete() : setArmed(true))}>
      <Trash2 size={13} aria-hidden="true" />
      <span>{armed ? 'Delete for good?' : 'Delete'}</span>
    </button>
  );
}

export interface OpenConversation {
  title: string;
  pinned: boolean;
  onRename: (title: string) => void;
  onPin: (pinned: boolean) => void;
  onDelete: () => void;
}

/** The title of the conversation on screen, and what can be done with it. */
export function ConversationMenu({ title, hint, conversation }: { title: string; hint?: string; conversation?: OpenConversation }): ReactElement {
  // The bar cuts what comes out of it, so the menu is placed on the window.
  const [at, setAt] = useState<{ left: number; top: number } | null>(null);
  const open = at !== null;
  const close = (): void => setAt(null);
  const [draft, setDraft] = useState<string | null>(null);
  const box = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open) return;
    const away = (event: MouseEvent): void => {
      if (!box.current?.contains(event.target as Node)) close();
    };
    const escape = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') close();
    };
    window.addEventListener('mousedown', away);
    window.addEventListener('keydown', escape);
    return () => {
      window.removeEventListener('mousedown', away);
      window.removeEventListener('keydown', escape);
    };
  }, [open]);

  function save(): void {
    const next = draft?.trim();
    setDraft(null);
    if (next && next !== conversation?.title) conversation?.onRename(next);
  }
  const choose = (act: () => void) => () => {
    close();
    act();
  };

  if (draft !== null) {
    return (
      <input
        className="cc-input kp-title-input"
        aria-label="Conversation title"
        value={draft}
        autoFocus
        onChange={(event) => setDraft(event.target.value)}
        onBlur={save}
        onKeyDown={(event) => {
          if (event.key === 'Enter') save();
          if (event.key === 'Escape') setDraft(null);
        }}
      />
    );
  }
  return (
    <>
      <span className="kp-ag-topbar-title" title={hint}>
        {title}
      </span>
      {conversation && (
        <div className="kp-title-menu" ref={box}>
          <button
            type="button"
            className={`ag-icon-btn kp-topbar-btn ${open ? 'active' : ''}`}
            aria-label="Conversation actions"
            aria-haspopup="menu"
            aria-expanded={open}
            onClick={(event) => {
              const button = event.currentTarget.getBoundingClientRect();
              setAt(open ? null : { left: Math.min(button.left, window.innerWidth - 176), top: button.bottom + 6 });
            }}
          >
            <MoreVertical size={14} aria-hidden="true" />
          </button>
          {open && (
            <div className="kp-conv-popover" role="menu" style={at}>
              <button type="button" role="menuitem" onClick={choose(() => setDraft(conversation.title))}>
                <Pencil size={13} aria-hidden="true" />
                <span>Rename</span>
              </button>
              <button type="button" role="menuitem" onClick={choose(() => conversation.onPin(!conversation.pinned))}>
                <Pin size={13} aria-hidden="true" />
                <span>{conversation.pinned ? 'Unpin' : 'Pin'}</span>
              </button>
              <DeleteItem onDelete={choose(conversation.onDelete)} />
            </div>
          )}
        </div>
      )}
    </>
  );
}
