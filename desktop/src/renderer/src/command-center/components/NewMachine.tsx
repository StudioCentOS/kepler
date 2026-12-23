// The form of a new Google Cloud machine. The price is asked again at each change, and the button that
// makes the machine carries the price it was shown with: the server refuses any other.
import { useEffect, useMemo, useState, type FormEvent, type ReactElement } from 'react';
import type { CloudMachineChange, CloudMachineOptions, CloudMachinePrice, CloudMachineProfile, CloudMachineSpec } from '../../../../shared/commandCenter';
import { api } from '../apiClient';

export interface MachineDraft {
  name: string;
  zone: string;
  machineType: string;
  image: string;
  diskGb: string;
  diskType: string;
  gpu: string;
  gpuCount: string;
  spot: boolean;
  hours: string;
  publicAddress: boolean;
  sshKey: string;
  profile: string;
}

const EMPTY: MachineDraft = {
  name: '', zone: '', machineType: '', image: '', diskGb: '50', diskType: 'pd-balanced', gpu: '', gpuCount: '1',
  spot: false, hours: '4', publicAddress: true, sshKey: '', profile: '',
};

export const money = (amount: number, currency: string): string =>
  new Intl.NumberFormat([], { style: 'currency', currency, maximumFractionDigits: amount < 10 ? 3 : 0 }).format(amount);

/** What is sent, or nothing while a part is still to choose. */
export function specOf(draft: MachineDraft, project: string): CloudMachineSpec | null {
  const disk = Number(draft.diskGb);
  const hours = draft.hours === '' ? undefined : Number(draft.hours);
  if (!project || !draft.zone || !draft.machineType || !draft.image || !Number.isInteger(disk) || disk < 10) return null;
  if (hours !== undefined && (!Number.isInteger(hours) || hours < 1)) return null;
  return {
    project,
    // A price does not depend on the name: one stands in until it is written.
    name: draft.name || 'machine',
    zone: draft.zone,
    machine_type: draft.machineType,
    image: draft.image,
    disk_gb: disk,
    disk_type: draft.diskType,
    ...(draft.gpu && { gpu: draft.gpu, gpu_count: Number(draft.gpuCount) || 1 }),
    spot: draft.spot,
    ...(hours !== undefined && { stop_after_hours: hours }),
    public_address: draft.publicAddress,
    ...(draft.sshKey.trim() && { ssh_key: draft.sshKey.trim() }),
    ...(draft.profile && { profile: draft.profile }),
  };
}

export const withProfile = (draft: MachineDraft, profile: CloudMachineProfile | undefined): MachineDraft =>
  profile
    ? { ...draft, profile: profile.id, machineType: profile.machine_type, gpu: profile.gpu, gpuCount: '1', image: profile.image, diskGb: String(profile.disk_gb), diskType: profile.disk_type }
    : { ...draft, profile: '' };

const isName = (name: string): boolean => /^[a-z]([-a-z0-9]{0,61}[a-z0-9])?$/.test(name);

export function PriceCard({ price }: { price: CloudMachinePrice }): ReactElement {
  const say = (amount: number): string => money(amount, price.currency);
  return (
    <div className="kp-cloud-price">
      <p><strong>{say(price.hourly)}</strong> an hour</p>
      <p>{price.until_stop === null ? `${say(price.monthly)} a month if it is never stopped` : `${say(price.until_stop)} at the most before it stops by itself`}</p>
      <ul>
        {price.lines.map((line) => (
          <li key={line.label}><span>{line.label}</span><span>{say(line.hourly)}</span></li>
        ))}
      </ul>
      <small>An estimate, at Google’s list price. Not counted: {price.not_counted.join(', ')}.</small>
    </div>
  );
}

export function NewMachine({ onMade }: { onMade: (change: CloudMachineChange) => void }): ReactElement {
  const [draft, setDraft] = useState(EMPTY);
  const [options, setOptions] = useState<CloudMachineOptions | null>(null);
  const [price, setPrice] = useState<{ of: string; value: CloudMachinePrice } | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const set = (change: Partial<MachineDraft>): void => setDraft((now) => ({ ...now, ...change }));

  useEffect(() => {
    let left = false;
    setError('');
    api
      .getMachineOptions({ zone: draft.zone })
      .then((next) => !left && setOptions(next))
      .catch((err: unknown) => !left && setError(err instanceof Error ? err.message : 'Google Cloud did not answer'));
    return () => {
      left = true;
    };
  }, [draft.zone]);

  const spec = useMemo(() => specOf(draft, options?.project ?? ''), [draft, options?.project]);
  // The name and the SSH key do not move the price.
  const asked = spec ? JSON.stringify({ ...spec, name: 'machine', ssh_key: undefined }) : '';
  useEffect(() => {
    if (!asked) return;
    let left = false;
    const wait = setTimeout(() => {
      setError('');
      api
        .priceMachine(JSON.parse(asked) as CloudMachineSpec)
        .then((value) => !left && setPrice({ of: asked, value }))
        .catch((err: unknown) => !left && setError(err instanceof Error ? err.message : 'The price could not be read'));
    }, 400);
    return () => {
      left = true;
      clearTimeout(wait);
    };
  }, [asked]);
  const shown = price && price.of === asked ? price.value : null;

  const kinds = options?.machine_types ?? [];
  const kind = kinds.find((item) => item.name === draft.machineType);
  const gpu = options?.gpus.find((item) => item.name === draft.gpu);
  const wanted = (draft.gpu || kind?.gpu || '').replace('nvidia-tesla-', '').replace('nvidia-', '').replaceAll('-', '_').toUpperCase();
  const quota = wanted ? options?.quotas.find((item) => item.metric === `${draft.spot ? 'PREEMPTIBLE_' : ''}NVIDIA_${wanted}_GPUS`) : undefined;
  const profile = options?.profiles.find((item) => item.id === draft.profile);

  function make(event: FormEvent): void {
    event.preventDefault();
    if (!spec || !shown || !isName(draft.name)) return;
    setBusy(true);
    setError('');
    api
      .createMachine(spec, shown.hourly)
      .then(onMade)
      .catch((err: unknown) => {
        setPrice(null);
        setError(err instanceof Error ? err.message : 'Google Cloud did not answer');
      })
      .finally(() => setBusy(false));
  }

  return (
    <form className="kp-cloud-form" onSubmit={make}>
      <label className="cc-field">
        <span className="cc-label">Name</span>
        <input className="cc-input" maxLength={63} placeholder="render-one" autoComplete="off" value={draft.name} onChange={(e) => set({ name: e.target.value.toLowerCase() })} />
        {draft.name && !isName(draft.name) && <small>Small letters, digits and dashes, starting with a letter.</small>}
      </label>
      <label className="cc-field">
        <span className="cc-label">Ready setup</span>
        <select className="cc-select" value={draft.profile} onChange={(e) => setDraft((now) => withProfile(now, options?.profiles.find((item) => item.id === e.target.value)))}>
          <option value="">None, an empty machine</option>
          {options?.profiles.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}
        </select>
        {profile && <small>{profile.description}</small>}
      </label>
      <label className="cc-field">
        <span className="cc-label">Zone</span>
        <select className="cc-select" value={draft.zone} onChange={(e) => set({ zone: e.target.value })}>
          <option value="">{options ? 'Choose a zone' : 'Reading the zones…'}</option>
          {options?.zones.map((zone) => <option key={zone}>{zone}</option>)}
        </select>
      </label>
      {!profile && (
        <>
          <label className="cc-field">
            <span className="cc-label">Machine</span>
            <select className="cc-select" disabled={kinds.length === 0} value={draft.machineType} onChange={(e) => set({ machineType: e.target.value, ...(!e.target.value.startsWith('n1-') && { gpu: '' }) })}>
              <option value="">{draft.zone ? 'Choose a machine' : 'After the zone'}</option>
              {kinds.map((item) => <option key={item.name} value={item.name}>{`${item.name}: ${item.cpus} vCPU, ${item.memory_gb} GB${item.gpu ? ', GPU inside' : ''}`}</option>)}
            </select>
          </label>
          <label className="cc-field">
            <span className="cc-label">GPU</span>
            <select className="cc-select" disabled={!draft.machineType.startsWith('n1-')} value={draft.gpu} onChange={(e) => set({ gpu: e.target.value, gpuCount: '1' })}>
              <option value="">{kind?.gpu ? 'Its own' : 'None'}</option>
              {options?.gpus.map((item) => <option key={item.name} value={item.name}>{item.label}</option>)}
            </select>
            {!draft.machineType.startsWith('n1-') && !kind?.gpu && <small>Google adds a GPU only to N1 machines.</small>}
          </label>
          {gpu && gpu.most > 1 && (
            <label className="cc-field">
              <span className="cc-label">How many GPUs</span>
              <input type="number" className="cc-input" min={1} max={gpu.most} value={draft.gpuCount} onChange={(e) => set({ gpuCount: e.target.value })} />
            </label>
          )}
          <label className="cc-field">
            <span className="cc-label">System</span>
            <select className="cc-select" value={draft.image} onChange={(e) => set({ image: e.target.value })}>
              <option value="">Choose a system</option>
              {options?.images.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}
            </select>
          </label>
        </>
      )}
      <div className="kp-cloud-two">
        <label className="cc-field">
          <span className="cc-label">Disk, GB</span>
          <input type="number" className="cc-input" min={10} max={4096} value={draft.diskGb} onChange={(e) => set({ diskGb: e.target.value })} />
        </label>
        <label className="cc-field">
          <span className="cc-label">Stops by itself after, hours</span>
          <input type="number" className="cc-input" min={1} max={2880} placeholder="Never" value={draft.hours} onChange={(e) => set({ hours: e.target.value })} />
        </label>
      </div>
      {draft.hours === '' && <small className="kp-cloud-warn">It runs, and costs, until somebody stops it.</small>}
      {quota && quota.used >= quota.limit && <small className="kp-cloud-warn">Your Google quota for this GPU here is {quota.limit} and {quota.used} are in use. Google will refuse until you ask it for more.</small>}
      <label className="kp-cloud-check"><input type="checkbox" checked={draft.spot} onChange={(e) => set({ spot: e.target.checked })} /> Cheaper, but Google can stop it at any time</label>
      <label className="kp-cloud-check"><input type="checkbox" checked={draft.publicAddress} onChange={(e) => set({ publicAddress: e.target.checked })} /> Public address, needed to download and to connect from outside</label>
      <label className="cc-field">
        <span className="cc-label">Your public SSH key, optional</span>
        <input className="cc-input" autoComplete="off" placeholder="ssh-ed25519 …" value={draft.sshKey} onChange={(e) => set({ sshKey: e.target.value })} />
        <small>It signs you in as the user kepler.</small>
      </label>
      {error && <div className="cc-alert" role="alert">{error}</div>}
      {shown ? <PriceCard price={shown} /> : <p className="kp-cloud-waiting">{asked && !error ? 'Reading the price from Google…' : 'The price shows up when the machine is chosen.'}</p>}
      <button type="submit" className="kp-gold-cta" disabled={!spec || !shown || busy || !isName(draft.name)}>
        {busy ? 'Making it…' : shown ? `Make it for ${money(shown.hourly, shown.currency)} an hour` : 'Make it'}
      </button>
    </form>
  );
}
