// One menu surface for the whole app: fixed to the viewport, measured from the button that opened it,
// so it never drifts with the toolbar and never gets clipped by a scrolling container.
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactElement,
  type ReactNode,
} from 'react';
import { createPortal } from 'react-dom';
import { placePopover } from '../anchoredPopover';

interface Props {
  /** The element the menu belongs to. The menu is placed from its measured rectangle. */
  anchor: HTMLElement | null;
  onClose: () => void;
  label: string;
  className?: string;
  /** 'dialog' for a small form: a menu holds only menu items. */
  role?: 'menu' | 'dialog';
  children: ReactNode;
}

export function AnchoredMenu({ anchor, onClose, label, className, role = 'menu', children }: Props): ReactElement | null {
  const panelRef = useRef<HTMLDivElement | null>(null);
  const [style, setStyle] = useState<CSSProperties>({
    position: 'fixed',
    top: 0,
    left: 0,
    bottom: 'auto',
    visibility: 'hidden',
  });

  const reposition = useCallback(() => {
    const panel = panelRef.current;
    if (!panel) return;
    // A menu whose button was removed with its parent closes instead of jumping to the corner.
    if (!anchor || !anchor.isConnected) {
      onClose();
      return;
    }
    const rect = anchor.getBoundingClientRect();
    const placed = placePopover(
      { top: rect.top, bottom: rect.bottom, left: rect.left, right: rect.right },
      { width: panel.offsetWidth, height: panel.scrollHeight },
      { width: window.innerWidth, height: window.innerHeight },
    );
    setStyle({
      position: 'fixed',
      top: placed.top,
      left: placed.left,
      bottom: 'auto',
      width: placed.width,
      maxHeight: placed.maxHeight,
      overflowY: 'auto',
      visibility: 'visible',
    });
  }, [anchor, onClose]);

  useLayoutEffect(() => {
    reposition();
  }, [reposition]);

  useEffect(() => {
    const onPointerDown = (event: MouseEvent) => {
      const panel = panelRef.current;
      if (!panel) return;
      const target = event.target as Node;
      if (panel.contains(target)) return;
      if (anchor && anchor.contains(target)) return;
      onClose();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      const panel = panelRef.current;
      if (!panel) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        onClose();
        if (anchor) anchor.focus();
        return;
      }
      if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
      const items = Array.from(panel.querySelectorAll<HTMLElement>('button:not([disabled]), [role="menuitem"]'));
      if (items.length === 0) return;
      event.preventDefault();
      const current = document.activeElement as HTMLElement | null;
      const index = current ? items.indexOf(current) : -1;
      const next = event.key === 'ArrowDown' ? (index + 1) % items.length : (index <= 0 ? items.length - 1 : index - 1);
      items[next]?.focus();
    };
    document.addEventListener('mousedown', onPointerDown, true);
    document.addEventListener('keydown', onKeyDown, true);
    window.addEventListener('resize', reposition);
    window.addEventListener('scroll', reposition, true);
    return () => {
      document.removeEventListener('mousedown', onPointerDown, true);
      document.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('resize', reposition);
      window.removeEventListener('scroll', reposition, true);
    };
  }, [anchor, onClose, reposition]);

  if (typeof document === 'undefined') return null;

  return createPortal(
    <div
      ref={panelRef}
      className={`ag-popover-menu${className ? ` ${className}` : ''}`}
      style={style}
      role={role}
      aria-label={label}
      onMouseDown={(event) => event.stopPropagation()}
    >
      {children}
    </div>,
    document.body,
  );
}
