import type { ReactElement, ReactNode } from 'react';
import './surface.css';

/** A titled block of a page. */
export function Surface({ title, note, side, children }: { title: string; note?: string; side?: ReactNode; children?: ReactNode }): ReactElement {
  return (
    <section className="kp-sf" aria-label={title}>
      <header className="kp-sf-head">
        <div>
          <h2>{title}</h2>
          {note && <p>{note}</p>}
        </div>
        {side}
      </header>
      {children}
    </section>
  );
}

/** One line of a block. A note is cut to one line unless `wrap`. With onOpen its name is a button, and `active` marks the one that is open. */
export function SurfaceRow({ title, note, wrap, active, onOpen, children }: { title: string; note?: ReactNode; wrap?: boolean; active?: boolean; onOpen?: () => void; children?: ReactNode }): ReactElement {
  const text = (
    <>
      <strong>{title}</strong>
      {note && <small className={wrap ? 'is-wrapped' : undefined} title={!wrap && typeof note === 'string' ? note : undefined}>{note}</small>}
    </>
  );
  return (
    <li className={`kp-sf-row${active ? ' is-active' : ''}`}>
      {onOpen ? (
        <button type="button" className="kp-sf-row-main" aria-pressed={active} onClick={onOpen}>{text}</button>
      ) : (
        <span className="kp-sf-row-main">{text}</span>
      )}
      {children}
    </li>
  );
}

export function StatePill({ state, title, children }: { state: 'ok' | 'warn' | 'bad' | 'off' | 'plain'; title?: string; children: ReactNode }): ReactElement {
  return <span className={`kp-sf-pill is-${state}`} title={title}>{children}</span>;
}

export function Meter({ label, value, share }: { label: string; value: string; share: number }): ReactElement {
  const percent = Math.round(Math.min(1, Math.max(0, share)) * 100);
  return (
    <div className={`kp-sf-meter${percent >= 90 ? ' is-full' : ''}`}>
      <span>{label}</span>
      <b>{value}</b>
      <span className="kp-sf-meter-track" role="meter" aria-label={label} aria-valuenow={percent} aria-valuemin={0} aria-valuemax={100}>
        <i style={{ width: `${percent}%` }} />
      </span>
    </div>
  );
}
