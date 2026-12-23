// Google Cloud on the Cloud page: the key, the machines and what each can do.
import { useEffect, useState, type ChangeEvent, type FormEvent, type ReactElement } from 'react';
import { KeyRound, Loader2, Play, Plus, Square, Trash2 } from 'lucide-react';
import type { CloudCredentialSummary, CloudGcpInstance, CloudGcpInstancesResponse, CloudMachineChange } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { NewMachine } from './NewMachine';
import { StatePill, Surface, SurfaceRow } from './Surface';
import { SideSheet } from './UiStates';

const failure = (err: unknown): string => (err instanceof Error ? err.message : 'Google Cloud did not answer');

/** The name inside the key file, or nothing when it is not the key of a service account. */
export function keyName(text: string): string {
  try {
    const key = JSON.parse(text) as { type?: string; project_id?: string; private_key?: string };
    return key?.type === 'service_account' && key.private_key && key.project_id ? key.project_id : '';
  } catch {
    return '';
  }
}

function ConnectKey({ onDone }: { onDone: () => void }): ReactElement {
  const [key, setKey] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const project = keyName(key);

  const pick = (event: ChangeEvent<HTMLInputElement>): void => {
    setError('');
    setKey('');
    void event.target.files?.[0]?.text().then((text) => {
      setKey(text);
      if (!keyName(text)) setError('This is not the JSON key of a service account.');
    });
  };
  const save = (event: FormEvent): void => {
    event.preventDefault();
    setBusy(true);
    api
      .addCloudCredential({ provider: 'gcp', name: project, secret: key })
      .then(onDone)
      .catch((err: unknown) => setError(failure(err)))
      .finally(() => setBusy(false));
  };

  return (
    <form className="kp-cloud-form" onSubmit={save}>
      <p>In Google Cloud, make a service account with the role Compute Admin, turn on the Compute Engine and Cloud Billing APIs, and download its key as JSON. Kepler seals the key in its vault and never shows it again.</p>
      <label className="cc-field">
        <span className="cc-label">Key file</span>
        <input type="file" className="cc-input" accept="application/json,.json" onChange={pick} />
      </label>
      {project && <p>Project <strong>{project}</strong></p>}
      {error && <div className="cc-alert" role="alert">{error}</div>}
      <button type="submit" className="kp-gold-cta" disabled={!project || busy}>{busy ? 'Connecting…' : 'Connect'}</button>
    </form>
  );
}

function DeleteMachine({ machine, busy, onDelete }: { machine: CloudGcpInstance; busy: boolean; onDelete: (name: string) => void }): ReactElement {
  const [name, setName] = useState('');
  return (
    <form
      className="kp-cloud-form"
      onSubmit={(event) => {
        event.preventDefault();
        onDelete(name);
      }}
    >
      <p>The machine and its disk are gone for good. What is on the disk cannot be brought back.</p>
      <label className="cc-field">
        <span className="cc-label">Write {machine.name} to delete it</span>
        <input className="cc-input" autoComplete="off" value={name} onChange={(event) => setName(event.target.value)} />
      </label>
      <button type="submit" className="cc-btn cc-btn-danger" disabled={name !== machine.name || busy}>{busy ? 'Deleting…' : 'Delete the machine'}</button>
    </form>
  );
}

const WORDS: Record<string, string> = { RUNNING: 'Running', TERMINATED: 'Stopped', STAGING: 'Starting', PROVISIONING: 'Starting', STOPPING: 'Stopping', SUSPENDED: 'Suspended' };

export function machineNote(machine: CloudGcpInstance): string {
  const stop = machine.stops_at && machine.status === 'RUNNING' ? `stops ${new Date(machine.stops_at).toLocaleString([], { dateStyle: 'short', timeStyle: 'short' })}` : '';
  return [machine.machine_type, machine.gpu?.replace('nvidia-', '').replace('tesla-', '').toUpperCase(), machine.zone, machine.external_ip, stop].filter(Boolean).join(' · ');
}

/** True while the list still has to change by itself. */
export const isMoving = (machines: readonly CloudGcpInstance[], made: CloudMachineChange | null): boolean =>
  machines.some((machine) => !['RUNNING', 'TERMINATED', 'SUSPENDED'].includes(machine.status)) ||
  (made?.status === 'running' && !machines.some((machine) => machine.name === made.name && machine.project === made.project));

export function CloudMachines({ instances, credentials, canSpend, onChanged }: {
  instances: CloudGcpInstancesResponse;
  credentials: readonly CloudCredentialSummary[];
  canSpend: boolean;
  onChanged: () => Promise<void>;
}): ReactElement {
  const [sheet, setSheet] = useState<'key' | 'new' | null>(null);
  const [leaving, setLeaving] = useState<CloudGcpInstance | null>(null);
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');
  const [made, setMade] = useState<CloudMachineChange | null>(null);
  const keys = credentials.filter((credential) => credential.provider === 'gcp');

  const moving = isMoving(instances.instances, made);
  useEffect(() => {
    if (!moving) return;
    const look = setInterval(() => void onChanged(), 8000);
    return () => clearInterval(look);
  }, [moving, onChanged]);

  const act = (key: string, work: () => Promise<unknown>): void => {
    setBusy(key);
    setError('');
    work()
      .catch((err: unknown) => setError(failure(err)))
      .then(() => onChanged())
      .finally(() => {
        setBusy('');
        setLeaving(null);
      });
  };
  const removeKey = (key: CloudCredentialSummary): void => {
    if (window.confirm(`Disconnect ${key.name}? Kepler forgets the key. The machines stay as they are and go on costing.`)) act(key.id, () => api.removeCloudCredential(key.id));
  };

  return (
    <Surface
      title="Google Cloud"
      note={keys.length > 0 ? 'Machines with or without a GPU. The price comes before each one.' : undefined}
      side={
        keys.length === 0 ? (
          canSpend ? (
            <button type="button" className="cc-btn cc-btn-sm" onClick={() => setSheet('key')}><KeyRound size={14} aria-hidden="true" /> Connect</button>
          ) : (
            <StatePill state="off">Not connected</StatePill>
          )
        ) : (
          canSpend && <button type="button" className="cc-btn cc-btn-sm cc-btn-primary" onClick={() => setSheet('new')}><Plus size={14} aria-hidden="true" /> New machine</button>
        )
      }
    >
      {(error || instances.problem) && <div className="cc-alert kp-cloud-alert" role="alert">{error || instances.problem}</div>}
      {made && (
        <div className="kp-cloud-made" role="status">
          <p>{made.status === 'succeeded' ? `${made.name} is running.` : `Google is still making ${made.name}. It shows up here by itself.`}</p>
          {made.open_with && <p>Its setup takes some minutes. Then run this and open http://127.0.0.1:8188<code>{made.open_with}</code></p>}
        </div>
      )}
      {instances.instances.length > 0 || keys.length > 0 ? (
        <ul className="kp-sf-rows">
          {instances.instances.map((machine) => {
            const key = `${machine.project}/${machine.zone}/${machine.name}`;
            const running = machine.status === 'RUNNING';
            return (
              <SurfaceRow key={key} title={machine.name} note={machineNote(machine)}>
                <StatePill state={running ? 'ok' : 'off'}>{WORDS[machine.status] ?? machine.status.toLowerCase()}</StatePill>
                {canSpend && keys.length > 0 && (
                  <span className="kp-cloud-acts">
                    {(running || machine.status === 'TERMINATED') && (
                      <button type="button" className="cc-btn cc-btn-sm" disabled={busy !== ''} aria-label={`${running ? 'Stop' : 'Start'} ${machine.name}`} onClick={() => act(key, () => api.changeMachine(machine, running ? 'stop' : 'start'))}>
                        {busy === key ? <Loader2 size={14} className="kp-spin" aria-hidden="true" /> : running ? <Square size={14} aria-hidden="true" /> : <Play size={14} aria-hidden="true" />}
                        {running ? 'Stop' : 'Start'}
                      </button>
                    )}
                    <button type="button" className="cc-btn cc-btn-sm" disabled={busy !== ''} aria-label={`Delete ${machine.name}`} title="Delete" onClick={() => setLeaving(machine)}>
                      <Trash2 size={14} aria-hidden="true" />
                    </button>
                  </span>
                )}
              </SurfaceRow>
            );
          })}
          {keys.map((credential) => (
            <SurfaceRow key={credential.id} title={credential.name} note="Key of the service account, sealed in the vault">
              {canSpend && <button type="button" className="cc-btn cc-btn-sm" disabled={busy !== ''} onClick={() => removeKey(credential)}>Disconnect</button>}
            </SurfaceRow>
          ))}
        </ul>
      ) : (
        <p className="kp-sf-none">Connect the key of a service account to make a machine, with a GPU when you need one, and to see the ones you have.</p>
      )}

      <SideSheet open={sheet === 'key'} title="Connect Google Cloud" onClose={() => setSheet(null)}>
        {sheet === 'key' && (
          <ConnectKey
            onDone={() => {
              setSheet(null);
              void onChanged();
            }}
          />
        )}
      </SideSheet>
      <SideSheet open={sheet === 'new'} title="New machine" subtitle="Nothing is made before you accept the price." onClose={() => setSheet(null)}>
        {sheet === 'new' && (
          <NewMachine
            onMade={(change) => {
              setMade(change);
              setSheet(null);
              void onChanged();
            }}
          />
        )}
      </SideSheet>
      <SideSheet open={Boolean(leaving)} title={`Delete ${leaving?.name ?? ''}`} onClose={() => setLeaving(null)}>
        {leaving && <DeleteMachine machine={leaving} busy={busy !== ''} onDelete={(name) => act(name, () => api.deleteMachine(leaving, name))} />}
      </SideSheet>
    </Surface>
  );
}
