import { useCallback, useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { api, type DefectList, type DefectRecord } from '../apiClient';
import { formatRelativeTime } from '../agentManagerHelpers';
import { StatePill, Surface, SurfaceRow } from '../components/Surface';

type Pill = Parameters<typeof StatePill>[0]['state'];

const STATES: Record<DefectRecord['state'], [Pill, string]> = {
  new: ['plain', 'starts next'],
  person: ['warn', 'waits for you'],
  planning: ['plain', 'being planned'],
  working: ['plain', 'being repaired'],
  saved: ['plain', 'waits for the branch'],
  repaired: ['ok', 'repaired, not released'],
  released: ['warn', 'not repaired'],
  lost: ['off', 'with somebody else'],
  gone: ['off', 'over by itself'],
};

const REASONS: Record<string, string> = {
  needs_person: 'Kepler does not decide on this alone.',
  not_in_code: 'There was nothing to change in the code.',
  plan_refused: 'The plan had orders that cannot run.',
  run_failed: 'The repair did not pass its check or its review.',
  stopped: 'The work stopped before its end.',
};

const STARTABLE = new Set<DefectRecord['state']>(['person', 'released', 'lost']);

export function describeDefect(defect: DefectRecord): string {
  const what = `${defect.kind}, ${defect.errorCode}`.replaceAll('_', ' ');
  const facts = [what.charAt(0).toUpperCase() + what.slice(1), defect.times === 1 ? 'once' : `${defect.times} times`];
  if (defect.since) facts.push(`since ${formatRelativeTime(defect.since)}`);
  if (defect.commit) facts.push(defect.commit.slice(0, 7));
  const why = defect.reason && REASONS[defect.reason];
  return why ? `${why} ${facts.join(' · ')}` : facts.join(' · ');
}

export function DefectRows({ defects, busy, onStart }: { defects: DefectRecord[]; busy: boolean; onStart: (id: string) => void }): ReactElement {
  return (
    <ul className="kp-sf-rows">
      {defects.map((defect) => {
        const [pill, said] = STATES[defect.state] ?? ['plain', defect.state];
        return (
          <SurfaceRow key={defect.id} title={defect.subject} note={describeDefect(defect)} wrap>
            <StatePill state={pill}>{said}</StatePill>
            {STARTABLE.has(defect.state) && (
              <button type="button" className="cc-btn cc-btn-sm" disabled={busy} aria-label={`Repair ${defect.subject}`} onClick={() => onStart(defect.id)}>Repair</button>
            )}
          </SurfaceRow>
        );
      })}
    </ul>
  );
}

/** The faults a product found in itself: where Kepler reads them, and what became of each. */
export function ProjectDefects({ projectId, onToast }: { projectId: string; onToast: (message: string) => void }): ReactElement | null {
  const [list, setList] = useState<DefectList | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    const answer = await api.projectDefects(projectId).catch(() => null);
    // An engine of another version may answer something else: the panel stays away, the page stays up.
    if (Array.isArray(answer?.defects)) setList(answer);
  }, [projectId]);

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') void load();
    }, 30_000);
    return () => window.clearInterval(timer);
  }, [load]);

  async function act(what: () => Promise<unknown>, said: string): Promise<void> {
    setBusy(true);
    try {
      await what();
      onToast(said);
    } catch (error) {
      onToast(error instanceof Error ? error.message : 'That did not work.');
    }
    await load();
    setBusy(false);
  }

  function save(event: FormEvent<HTMLFormElement>): void {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const enabled = form.get('enabled') === 'on';
    const body = {
      address: String(form.get('address') ?? '').trim(),
      keyVariable: String(form.get('keyVariable') ?? '').trim(),
      launchesPerDay: Number(form.get('launchesPerDay')),
      enabled,
    };
    void act(() => api.setDefectSource(projectId, body), enabled ? 'Kepler reads the defects every minute' : 'Saved. No new defect is taken');
  }

  if (!list) return null;
  const source = list.source;
  const problem = source?.problem ?? (source && !source.keySet ? `${source.keyVariable} is not set on this server.` : null);
  const status: [Pill, string] = !source?.enabled ? ['off', 'off'] : problem ? ['bad', 'does not answer'] : ['ok', 'on'];
  return (
    <Surface
      title="Defects found by the product"
      note="Kepler reads them, repairs what is in the code and leaves the release to you."
      side={<StatePill state={status[0]}>{status[1]}</StatePill>}
    >
      {problem && <p className="kp-sf-foot" role="status">{problem}</p>}
      <DefectRows defects={list.defects} busy={busy} onStart={(id) => void act(() => api.startDefect(projectId, id), 'It starts within a minute')} />
      <details className="kp-sf-more">
        <summary>{source ? 'Where they come from' : 'Connect a product'}</summary>
        <form key={`${source?.address}:${source?.enabled}`} onSubmit={save}>
          <div className="kp-sf-field">
            <div>
              <label htmlFor="defects-address">Address</label>
              <p id="defects-address-note">The product answers at /defects under it. It must be https.</p>
            </div>
            <input id="defects-address" name="address" type="url" required className="cc-input" defaultValue={source?.address ?? ''} placeholder="https://product.example/api" autoComplete="off" aria-describedby="defects-address-note" />
          </div>
          <div className="kp-sf-field">
            <div>
              <label htmlFor="defects-key">Variable with the key</label>
              <p id="defects-key-note">Only its name, never the key. It is set where Kepler runs.</p>
            </div>
            <input id="defects-key" name="keyVariable" required pattern="KEPLER_DEFECTS_KEY[A-Z0-9_]*" className="cc-input" defaultValue={source?.keyVariable ?? 'KEPLER_DEFECTS_KEY'} autoComplete="off" spellCheck={false} aria-describedby="defects-key-note" />
          </div>
          <div className="kp-sf-field">
            <label htmlFor="defects-limit">Repairs in a day, at most</label>
            <input id="defects-limit" name="launchesPerDay" type="number" min={1} max={20} required className="cc-input" defaultValue={source?.launchesPerDay ?? 3} />
          </div>
          <div className="kp-sf-line kp-sf-foot">
            <label className="kp-sf-check"><input name="enabled" type="checkbox" defaultChecked={source?.enabled ?? false} />Take defects without asking me</label>
            <button type="submit" className="cc-btn" disabled={busy}>Save</button>
          </div>
        </form>
      </details>
    </Surface>
  );
}
