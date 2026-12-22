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

export function SurfaceRow({ title, note, children }: { title: string; note?: string; children?: ReactNode }): ReactElement {
  return (
    <li className="kp-sf-row">
      <span className="kp-sf-row-main">
        <strong>{title}</strong>
        {note && <small title={note}>{note}</small>}
      </span>
      {children}
    </li>
  );
}

export function StatePill({ state, children }: { state: 'ok' | 'bad' | 'off' | 'plain'; children: ReactNode }): ReactElement {
  return <span className={`kp-sf-pill is-${state}`}>{children}</span>;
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
