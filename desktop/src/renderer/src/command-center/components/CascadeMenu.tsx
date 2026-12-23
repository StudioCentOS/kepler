// A menu with any number of nested levels. Each level is its own fixed panel beside the row that opened
// it; pointer and keyboard drive the same open path.
import { AgentFace } from './AgentFace';
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactElement } from 'react';
import { createPortal } from 'react-dom';
import { Check, ChevronRight, Search } from 'lucide-react';
import { placePopover } from '../anchoredPopover';
import { filterMenu, nextIndex, placeSubmenu, sectionRuns, type MenuNode } from '../cascadeMenu';
import './cascadeMenu.css';

interface Props {
  anchor: HTMLElement;
  label: string;
  nodes: MenuNode[];
  onClose: () => void;
  searchLabel?: string;
}

const HOVER_DELAY_MS = 120;

const itemsOf = (panel: Element | null): HTMLButtonElement[] =>
  panel ? Array.from(panel.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')) : [];

export function CascadeMenu({ anchor, label, nodes, onClose, searchLabel }: Props): ReactElement {
  const [query, setQuery] = useState('');
  const [path, setPath] = useState<string[]>([]);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const hoverTimer = useRef<number | undefined>(undefined);
  // The level that should receive focus once it has been rendered and placed.
  const pendingFocus = useRef<number | null>(null);

  const levels: MenuNode[][] = [filterMenu(nodes, query)];
  for (const id of path) {
    const children = levels[levels.length - 1]!.find((node) => node.id === id)?.children;
    if (!children?.length) break;
    levels.push(children);
  }

  const panel = useCallback(
    (level: number): HTMLElement | null => rootRef.current?.querySelector(`[data-level="${level}"]`) ?? null,
    [],
  );

  const close = useCallback(() => {
    onClose();
    anchor.focus();
  }, [anchor, onClose]);

  const closeLevel = (level: number): void => {
    const openerId = path[level - 1];
    setPath(path.slice(0, level - 1));
    itemsOf(panel(level - 1)).find((item) => item.dataset.nodeId === openerId)?.focus();
  };

  const openSubmenu = (level: number, node: MenuNode): void => {
    setPath([...path.slice(0, level), node.id]);
  };

  const hover = (level: number, node: MenuNode): void => {
    window.clearTimeout(hoverTimer.current);
    hoverTimer.current = window.setTimeout(() => {
      setPath((current) => (node.children?.length ? [...current.slice(0, level), node.id] : current.slice(0, level)));
    }, HOVER_DELAY_MS);
  };

  useEffect(() => () => window.clearTimeout(hoverTimer.current), []);

  useEffect(() => {
    const onPointerDown = (event: PointerEvent): void => {
      const target = event.target as Node;
      if (rootRef.current?.contains(target) || anchor.contains(target)) return;
      onClose();
    };
    document.addEventListener('pointerdown', onPointerDown, true);
    return () => document.removeEventListener('pointerdown', onPointerDown, true);
  }, [anchor, onClose]);

  const onKeyDown = (event: React.KeyboardEvent): void => {
    const target = event.target as HTMLElement;
    const level = Number(target.closest<HTMLElement>('[data-level]')?.dataset.level ?? 0);
    const items = itemsOf(panel(level));
    const index = items.indexOf(target as HTMLButtonElement);
    const node = levels[level]?.find((candidate) => candidate.id === target.dataset.nodeId);

    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      if (level > 0) closeLevel(level);
      else close();
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      items[nextIndex(index, event.key === 'ArrowDown' ? 1 : -1, items.length)]?.focus();
    } else if ((event.key === 'Home' || event.key === 'End') && index >= 0) {
      event.preventDefault();
      items[event.key === 'Home' ? 0 : items.length - 1]?.focus();
    } else if (event.key === 'ArrowRight' && node?.children?.length) {
      event.preventDefault();
      pendingFocus.current = level + 1;
      openSubmenu(level, node);
    } else if (event.key === 'ArrowLeft' && level > 0) {
      event.preventDefault();
      closeLevel(level);
    } else if (event.key === 'Tab') {
      close();
    }
  };

  const choose = (level: number, node: MenuNode): void => {
    if (node.children?.length) {
      pendingFocus.current = level + 1;
      openSubmenu(level, node);
      return;
    }
    close();
    node.onSelect?.();
  };

  return createPortal(
    <div ref={rootRef} className="kp-cascade" onKeyDown={onKeyDown}>
      {levels.map((list, level) => (
        <CascadePanel
          key={level === 0 ? 'root' : path[level - 1]}
          level={level}
          label={level === 0 ? label : (levels[level - 1]!.find((node) => node.id === path[level - 1])?.label ?? label)}
          anchor={anchor}
          openerId={path[level - 1]}
          parent={() => panel(level - 1)}
          measure={list.length}
          onPlaced={(element) => {
            if (pendingFocus.current !== level) return;
            pendingFocus.current = null;
            itemsOf(element)[0]?.focus();
          }}
        >
          {level === 0 && searchLabel && (
            <label className="kp-cascade-search">
              <Search size={13} aria-hidden="true" />
              <input
                autoFocus
                value={query}
                onChange={(event) => {
                  setQuery(event.target.value);
                  setPath([]);
                }}
                placeholder={searchLabel}
                aria-label={searchLabel}
              />
            </label>
          )}
          {list.length === 0 && <p className="kp-cascade-empty">No matches.</p>}
          {sectionRuns(list).map((run, runIndex) => (
            <div key={`${run.section ?? ''}-${runIndex}`} role="group" aria-label={run.section} className="kp-cascade-group">
              {run.section && <div className="kp-cascade-section">{run.section}</div>}
              {run.items.map((node, itemIndex) => (
                <button
                  key={node.id}
                  type="button"
                  role="menuitem"
                  data-node-id={node.id}
                  autoFocus={!searchLabel && level === 0 && runIndex === 0 && itemIndex === 0}
                  className={`kp-cascade-item${node.danger ? ' is-danger' : ''}${path[level] === node.id ? ' is-open' : ''}`}
                  aria-haspopup={node.children?.length ? 'menu' : undefined}
                  aria-expanded={node.children?.length ? path[level] === node.id : undefined}
                  onPointerEnter={() => hover(level, node)}
                  onClick={() => choose(level, node)}
                >
                  {node.face && <AgentFace id={node.face} name={node.label} size={20} paused />}
                  {node.dot && <span className={`kp-cascade-dot is-${node.dot}`} style={node.color ? { background: node.color } : undefined} aria-hidden="true" />}
                  <span className="kp-cascade-label">
                    {node.label}
                    {node.hint && <span className="kp-cascade-hint">{node.hint}</span>}
                  </span>
                  {node.checked && <Check size={13} aria-label="Selected" />}
                  {node.shortcut && <kbd>{node.shortcut}</kbd>}
                  {node.children?.length ? <ChevronRight size={13} aria-hidden="true" /> : null}
                </button>
              ))}
            </div>
          ))}
        </CascadePanel>
      ))}
    </div>,
    document.body,
  );
}

interface PanelProps {
  level: number;
  label: string;
  anchor: HTMLElement;
  openerId: string | undefined;
  parent: () => HTMLElement | null;
  measure: number;
  onPlaced: (element: HTMLElement) => void;
  children: React.ReactNode;
}

function CascadePanel({ level, label, anchor, openerId, parent, measure, onPlaced, children }: PanelProps): ReactElement {
  const ref = useRef<HTMLDivElement | null>(null);
  const [style, setStyle] = useState<CSSProperties>({ visibility: 'hidden', top: 0, left: 0 });

  const reposition = useCallback(() => {
    const element = ref.current;
    if (!element) return;
    const size = { width: element.offsetWidth, height: element.scrollHeight + 2 };
    const viewport = { width: window.innerWidth, height: window.innerHeight };
    if (level === 0) {
      const placed = placePopover(anchor.getBoundingClientRect(), size, viewport);
      setStyle({ top: placed.top, left: placed.left, maxHeight: placed.maxHeight });
      return;
    }
    const beside = parent();
    const row = beside?.querySelector(`[data-node-id="${CSS.escape(openerId ?? '')}"]`);
    if (!beside || !row) return;
    const placed = placeSubmenu(beside.getBoundingClientRect(), row.getBoundingClientRect(), size, viewport);
    setStyle({ top: placed.top, left: placed.left, maxHeight: placed.maxHeight });
  }, [anchor, level, openerId, parent]);

  // `parent` is a new function on every render; position only when the content or the opener changes.
  useLayoutEffect(() => {
    reposition();
  }, [anchor, level, openerId, measure]);

  useEffect(() => {
    if (style.visibility !== 'hidden' && ref.current) onPlaced(ref.current);
  }, [style]);

  useEffect(() => {
    window.addEventListener('resize', reposition);
    return () => window.removeEventListener('resize', reposition);
  }, [reposition]);

  return (
    <div ref={ref} className="kp-cascade-panel" role="menu" aria-label={label} data-level={level} style={style}>
      {children}
    </div>
  );
}
