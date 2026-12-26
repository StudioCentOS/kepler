import type { ReactElement, ReactNode } from 'react';
import { ChevronRight } from 'lucide-react';

/** A group of the Market: its first cards are always in view, the title shows the rest. */
export function MarketSection({ title, count, open, onToggle, action, children }: { title: string; count?: number; open: boolean; onToggle: () => void; action?: ReactNode; children: ReactNode }): ReactElement {
  return (
    <section className="kp-market-section" aria-label={title}>
      <div className="kp-market-section-head">
        <button type="button" className="kp-ag-cust-drill-row" aria-expanded={open} onClick={onToggle}>
          <span className="kp-ag-cust-drill-left">
            <span className="kp-ag-cust-drill-title">{title}</span>
            {count !== undefined && <span className="kp-ag-cust-drill-count cc-num">{count}</span>}
          </span>
          <ChevronRight size={14} className="kp-ag-cust-drill-arrow" aria-hidden="true" />
        </button>
        {action}
      </div>
      {children}
    </section>
  );
}
