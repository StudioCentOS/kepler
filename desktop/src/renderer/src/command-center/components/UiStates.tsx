import { useEffect, useId, useRef, type ReactElement, type ReactNode } from 'react';
import {
  AlertCircle,
  CheckCircle2,
  ChevronDown,
  Circle,
  Clock,
  Loader2,
  RefreshCw,
  ShieldAlert,
  X,
  XCircle,
} from 'lucide-react';
import { KeplerMark } from '../KeplerBrand';
import { describeStepState } from '../uiPrimitives';

export interface ViewSkeletonProps {
  shape?: 'list' | 'cards' | 'overview' | 'thread';
  label?: string;
}

export function ViewSkeleton({ shape = 'list', label = 'Loading workspace data' }: ViewSkeletonProps): ReactElement {
  return (
    <div className={`kp-skeleton kp-skeleton--${shape}`} role="status" aria-live="polite" aria-label={label}>
      <span className="kp-sr-only">{label}</span>
      {shape === 'overview' && (
        <>
          <div className="kp-skel-header" aria-hidden="true">
            <div className="kp-skel-bar kp-skel-w-40 kp-skel-h-lg" />
            <div className="kp-skel-bar kp-skel-w-60" />
          </div>
          <div className="kp-skel-two-col" aria-hidden="true">
            <div className="kp-skel-card" />
            <div className="kp-skel-card" />
          </div>
          <div className="kp-skel-rows" aria-hidden="true">
            <div className="kp-skel-row" />
            <div className="kp-skel-row" />
            <div className="kp-skel-row" />
          </div>
        </>
      )}
      {shape === 'cards' && (
        <div className="kp-skel-grid" aria-hidden="true">
          <div className="kp-skel-card" />
          <div className="kp-skel-card" />
          <div className="kp-skel-card" />
          <div className="kp-skel-card" />
        </div>
      )}
      {shape === 'thread' && (
        <div className="kp-skel-thread" aria-hidden="true">
          <div className="kp-skel-bar kp-skel-w-40 kp-skel-h-lg" />
          <div className="kp-skel-bar kp-skel-w-80" />
          <div className="kp-skel-bar kp-skel-w-60" />
          <div className="kp-skel-card" />
        </div>
      )}
      {shape === 'list' && (
        <div className="kp-skel-rows" aria-hidden="true">
          <div className="kp-skel-row" />
          <div className="kp-skel-row" />
          <div className="kp-skel-row" />
          <div className="kp-skel-row" />
          <div className="kp-skel-row" />
        </div>
      )}
    </div>
  );
}

export interface EmptyStateCardProps {
  title: string;
  description: string;
  actionLabel?: string;
  onAction?: () => void;
  icon?: ReactNode;
}

export function EmptyStateCard({
  title,
  description,
  actionLabel,
  onAction,
  icon,
}: EmptyStateCardProps): ReactElement {
  return (
    <div className="kp-empty-state">
      <div className="kp-empty-state-icon" aria-hidden="true">
        {icon ?? <KeplerMark size={26} />}
      </div>
      <h2 className="kp-empty-state-title">{title}</h2>
      <p className="kp-empty-state-desc">{description}</p>
      {actionLabel && onAction && (
        <button type="button" className="cc-btn cc-btn-primary kp-touch-btn" onClick={onAction}>
          {actionLabel}
        </button>
      )}
    </div>
  );
}

export interface ErrorStateCardProps {
  message: string;
  onRetry?: () => void;
  retryLabel?: string;
}

export function ErrorStateCard({
  message,
  onRetry,
  retryLabel = 'Retry',
}: ErrorStateCardProps): ReactElement {
  return (
    <div className="kp-error-state" role="alert">
      <div className="kp-error-state-body">
        <AlertCircle size={18} aria-hidden="true" />
        <span>{message}</span>
      </div>
      {onRetry && (
        <button type="button" className="cc-btn kp-touch-btn" onClick={onRetry}>
          <RefreshCw size={14} aria-hidden="true" />
          <span>{retryLabel}</span>
        </button>
      )}
    </div>
  );
}

export interface FilterChipOption {
  id: string;
  label: string;
  count: number;
}

export interface FilterChipBarProps {
  options?: FilterChipOption[];
  chips?: FilterChipOption[];
  selectedId?: string;
  activeId?: string;
  onSelect?: (id: string) => void;
  onChange?: (id: string) => void;
  ariaLabel?: string;
  label?: string;
}

export function FilterChipBar({
  options,
  chips,
  selectedId,
  activeId,
  onSelect,
  onChange,
  ariaLabel,
  label,
}: FilterChipBarProps): ReactElement {
  const items = options ?? chips ?? [];
  const currentId = selectedId ?? activeId ?? '';
  const handleSelect = onSelect ?? onChange ?? (() => undefined);
  const groupLabel = ariaLabel ?? label ?? 'Filter';

  return (
    <div className="kp-filter-chips" role="group" aria-label={groupLabel}>
      {items.map((opt) => {
        const active = opt.id === currentId;
        return (
          <button
            key={opt.id}
            type="button"
            className={`kp-filter-chip ${active ? 'active' : ''}`}
            aria-pressed={active}
            onClick={() => handleSelect(opt.id)}
          >
            <span>{opt.label}</span>
            <span className="kp-filter-chip-count cc-num">{opt.count}</span>
          </button>
        );
      })}
    </div>
  );
}

export interface SideSheetProps {
  open: boolean;
  title: string;
  subtitle?: string;
  onClose: () => void;
  children: ReactNode;
  width?: 'sm' | 'md' | 'lg';
}

export function SideSheet({
  open,
  title,
  subtitle,
  onClose,
  children,
  width = 'md',
}: SideSheetProps): ReactElement | null {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const closeBtnRef = useRef<HTMLButtonElement | null>(null);
  const titleId = useId();

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!open || !dialog || dialog.open) return;
    dialog.showModal();
    // A form opens on its first field, anything else on the button that closes it.
    (dialog.querySelector<HTMLElement>('form :is(input, select, textarea):not([type="hidden"], :disabled)') ?? closeBtnRef.current)?.focus();
    // Unmounting a modal dialog (the parent switched a screen) must not leave the page inert.
    return () => {
      if (dialog.open) dialog.close();
    };
  }, [open]);

  // Light dismiss is progressive enhancement: without `closedby` the backdrop stays inert.
  useEffect(() => {
    const dialog = dialogRef.current;
    if (!open || !dialog || 'closedBy' in HTMLDialogElement.prototype) return;
    const outside = (event: PointerEvent): boolean => {
      const rect = dialog.getBoundingClientRect();
      return (
        event.clientX < rect.left ||
        event.clientX > rect.right ||
        event.clientY < rect.top ||
        event.clientY > rect.bottom
      );
    };
    let pressedOutside = false;
    const onDown = (event: PointerEvent): void => {
      pressedOutside = outside(event);
    };
    const onUp = (event: PointerEvent): void => {
      if (pressedOutside && outside(event)) dialog.close();
    };
    dialog.addEventListener('pointerdown', onDown);
    dialog.addEventListener('pointerup', onUp);
    return () => {
      dialog.removeEventListener('pointerdown', onDown);
      dialog.removeEventListener('pointerup', onUp);
    };
  }, [open]);

  if (!open) return null;

  return (
    <dialog
      ref={dialogRef}
      className={`kp-sheet kp-sheet--${width}`}
      aria-labelledby={titleId}
      {...({ closedby: 'any' } as Record<string, string>)}
      onClose={onClose}
    >
      <div className="kp-sheet-head">
        <div className="kp-sheet-title-wrap">
          <h2 id={titleId} className="kp-sheet-title">
            {title}
          </h2>
          {subtitle && <p className="kp-sheet-sub">{subtitle}</p>}
        </div>
        <button
          ref={closeBtnRef}
          type="button"
          className="kp-sheet-close"
          onClick={() => dialogRef.current?.close()}
          aria-label={`Close ${title}`}
        >
          <X size={16} aria-hidden="true" />
        </button>
      </div>
      <div className="kp-sheet-body">{children}</div>
    </dialog>
  );
}

export interface StepStateBadgeProps {
  status: string;
  detail?: string;
  /** Replaces the generic word ("Blocked") when the state has a more exact one ("Paused"). */
  label?: string;
}

export function StepStateBadge({ status, detail, label }: StepStateBadgeProps): ReactElement {
  const desc = describeStepState(status, detail);
  return (
    <span className={`kp-step-badge kp-step-badge--${desc.tone}`}>
      {desc.shape === 'check' && <CheckCircle2 size={13} aria-hidden="true" />}
      {desc.shape === 'x' && <XCircle size={13} aria-hidden="true" />}
      {desc.shape === 'clock' && <Clock size={13} aria-hidden="true" />}
      {desc.shape === 'shield' && <ShieldAlert size={13} aria-hidden="true" />}
      {desc.shape === 'spinner' && <Loader2 size={13} className="kp-spin" aria-hidden="true" />}
      {desc.shape === 'circle' && <Circle size={12} aria-hidden="true" />}
      <span>{label ?? desc.label}</span>
    </span>
  );
}

export interface ListShowMoreProps {
  remaining: number;
  total: number;
  onShowMore: () => void;
  label?: string;
}

export function ListShowMore({
  remaining,
  total,
  onShowMore,
  label = 'Show more',
}: ListShowMoreProps): ReactElement | null {
  if (remaining <= 0) return null;
  return (
    <div className="kp-show-more-wrap">
      <button type="button" className="cc-btn kp-touch-btn" onClick={onShowMore}>
        <ChevronDown size={14} aria-hidden="true" />
        <span>
          {label} ({remaining} remaining of {total})
        </span>
      </button>
    </div>
  );
}

export interface ConfirmDialogProps {
  open: boolean;
  title: string;
  description: string;
  details?: string;
  confirmLabel?: string;
  cancelLabel?: string;
  tone?: 'primary' | 'danger' | 'default';
  busy?: boolean;
  onConfirm: () => void | Promise<void>;
  onCancel: () => void;
}

export function ConfirmDialog({
  open,
  title,
  description,
  details,
  confirmLabel = 'Confirm',
  cancelLabel = 'Cancel',
  tone = 'primary',
  busy = false,
  onConfirm,
  onCancel,
}: ConfirmDialogProps): ReactElement | null {
  const cancelRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (!open) return;
    const prevFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    cancelRef.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !busy) {
        e.stopPropagation();
        onCancel();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('keydown', onKey);
      prevFocus?.focus();
    };
  }, [open, busy, onCancel]);

  if (!open) return null;

  return (
    <div
      className="kp-modal-backdrop kp-confirm-backdrop"
      role="presentation"
      onClick={() => {
        if (!busy) onCancel();
      }}
    >
      <div
        className="kp-modal-panel kp-confirm-dialog"
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="kp-confirm-title"
        aria-describedby="kp-confirm-desc"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="kp-modal-head">
          <div>
            <h2 id="kp-confirm-title" className="kp-modal-title">
              {title}
            </h2>
            <p id="kp-confirm-desc" className="kp-modal-sub">
              {description}
            </p>
          </div>
          <button
            type="button"
            className="kp-sheet-close"
            disabled={busy}
            aria-label={`Close ${title}`}
            onClick={onCancel}
          >
            <X size={16} aria-hidden="true" />
          </button>
        </div>

        {details && <pre className="kp-confirm-details cc-mono">{details}</pre>}

        <div className="kp-confirm-foot">
          <button
            ref={cancelRef}
            type="button"
            className="cc-btn kp-touch-btn"
            disabled={busy}
            onClick={onCancel}
          >
            {cancelLabel}
          </button>
          <button
            type="button"
            className={`cc-btn ${tone === 'danger' ? 'cc-btn-danger' : 'cc-btn-primary'} kp-touch-btn`}
            disabled={busy}
            onClick={() => void onConfirm()}
          >
            {busy ? 'Working…' : confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}

