// What the servers cost: prices a person wrote, what Google says was spent, and our estimate, each with its own name.
import { useState, type FormEvent, type ReactElement } from 'react';
import type { CloudCosts as Costs } from '../../../../shared/commandCenter';
import { formatRelativeTime } from '../agentManagerHelpers';
import { api } from '../apiClient';
import { useAsk } from './InstallConfirm';
import { removal } from '../installSummary';
import { StatePill, Surface, SurfaceRow } from './Surface';

export const money = (cents: number, currency: string): string => new Intl.NumberFormat('en', { style: 'currency', currency }).format(cents / 100);

/** What a person writes for a price, with a comma or a point; nothing when it is not one. */
export function centsOf(text: string): number | null {
  const match = /^(\d{1,7})(?:[.,](\d{1,2}))?$/.exec(text.trim());
  return match ? Number(match[1]) * 100 + Number((match[2] ?? '').padEnd(2, '0')) : null;
}

const day = (iso: string): string => new Date(iso).toLocaleDateString('en', { day: 'numeric', month: 'long', year: 'numeric' });

export function CloudCosts({ costs, servers }: { costs: Costs; servers: readonly string[] }): ReactElement {
  const { ask, question } = useAsk();
  const [now, setNow] = useState(costs);
  const [given, setGiven] = useState(costs);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [name, setName] = useState('');
  const [price, setPrice] = useState('');
  const [currency, setCurrency] = useState('EUR');
  const [table, setTable] = useState('');
  // The page was read again: what it says wins.
  if (given !== costs) {
    setGiven(costs);
    setNow(costs);
  }
  const cents = centsOf(price);
  const { google } = now;

  const act = (change: () => Promise<Costs>, after?: () => void): void => {
    setBusy(true);
    setError('');
    change()
      .then((answer) => {
        setNow(answer);
        after?.();
      })
      .catch((err: unknown) => setError(err instanceof Error ? err.message : 'Not saved'))
      .finally(() => setBusy(false));
  };
  const save = (event: FormEvent): void => {
    event.preventDefault();
    if (cents !== null) act(() => api.setServerPrice(name.trim(), cents, currency), () => {
      setName('');
      setPrice('');
    });
  };
  const connect = (event: FormEvent): void => {
    event.preventDefault();
    act(() => api.connectBillingExport(table), () => setTable(''));
  };

  return (
    <Surface title="Costs" note="Prices you wrote, and what Google says was spent. Estimates are always called so.">
      {error && <div className="cc-alert kp-cloud-alert" role="alert">{error}</div>}
      {google?.problem && <div className="cc-alert kp-cloud-alert" role="alert">The bill of Google could not be read: {google.problem}</div>}
      <ul className="kp-sf-rows">
        {now.servers.map((one) => (
          <SurfaceRow key={one.name} title={one.name} note={`Fixed price, written ${formatRelativeTime(one.entered_at)}`}>
            <strong>{money(one.monthly_cents, one.currency)} a month</strong>
            <button type="button" className="cc-btn cc-btn-sm" disabled={busy} aria-label={`Remove the price of ${one.name}`} onClick={() => ask(removal('Remove', `the price of ${one.name}`, 'The price you wrote is deleted. The machine is not touched.'), () => act(() => api.removeServerPrice(one.name)))}>Remove</button>
          </SurfaceRow>
        ))}
        {google?.spent.map((one) => (
          <SurfaceRow key={one.currency} title={`Google Cloud, ${google.month}`} wrap note={`Spent up to ${day(one.covers_until)}. ${one.estimate_cents === null ? 'Too few days for an estimate of the month.' : `Our estimate for the whole month: ${money(one.estimate_cents, one.currency)}.`}`}>
            {google.old && <StatePill state="warn" title="No new rows for three days">Old figure</StatePill>}
            <strong>{money(one.cents, one.currency)}</strong>
          </SurfaceRow>
        ))}
        {google && (
          <SurfaceRow title="Billing export" note={google.export_table}>
            {google.spent.length === 0 && <StatePill state="off">Not known</StatePill>}
            <button type="button" className="cc-btn cc-btn-sm" disabled={busy} onClick={() => act(() => api.connectBillingExport(google.export_table))}>Read again</button>
            <button type="button" className="cc-btn cc-btn-sm" disabled={busy} onClick={() => ask(removal('Disconnect', 'the bill of Google', 'Kepler stops reading what was spent. The export on Google stays.'), () => act(() => api.disconnectBillingExport()))}>Disconnect the bill</button>
          </SurfaceRow>
        )}
      </ul>
      <form className="kp-cloud-form kp-cloud-costs" onSubmit={save}>
        <div className="kp-cloud-two">
          <label className="cc-field">
            <span className="cc-label">Server</span>
            <input className="cc-input" list="kp-cost-servers" maxLength={80} required value={name} onChange={(event) => setName(event.target.value)} />
            <datalist id="kp-cost-servers">{servers.map((server) => <option key={server} value={server} />)}</datalist>
          </label>
          <label className="cc-field">
            <span className="cc-label">Price a month</span>
            <input className="cc-input" inputMode="decimal" required value={price} onChange={(event) => setPrice(event.target.value)} />
          </label>
          <label className="cc-field">
            <span className="cc-label">Currency</span>
            <select className="cc-select" value={currency} onChange={(event) => setCurrency(event.target.value)}>
              {['EUR', 'USD', 'GBP', 'CHF'].map((code) => <option key={code}>{code}</option>)}
            </select>
          </label>
          <button type="submit" className="cc-btn cc-btn-sm" disabled={busy || cents === null || !name.trim()}>Save the price</button>
        </div>
      </form>
      {!google && (
        <form className="kp-cloud-form kp-cloud-costs" onSubmit={connect}>
          <p>What was spent on Google Cloud is not connected. In the Google console open Billing, Billing export, turn on the standard export to BigQuery, and let the service account read that table and run queries. Then write its name here.</p>
          <label className="cc-field">
            <span className="cc-label">Table of the billing export</span>
            <input className="cc-input" autoComplete="off" placeholder="project.dataset.gcp_billing_export_v1_…" required value={table} onChange={(event) => setTable(event.target.value)} />
          </label>
          <button type="submit" className="cc-btn cc-btn-sm" disabled={busy || !table.trim()}>Connect the bill</button>
        </form>
      )}
      {question}
    </Surface>
  );
}
