// The other servers on the Cloud page: what each one says, and a restart or a new copy that asks for a password.
import { useState, type ReactElement } from 'react';
import { Loader2 } from 'lucide-react';
import type { CloudServer, CloudServersResponse } from '../../../../shared/commandCenter';
import { formatRelativeTime } from '../agentManagerHelpers';
import { api } from '../apiClient';
import { Meter, StatePill, Surface, SurfaceRow } from './Surface';

type HostState = { state: 'ok' | 'warn' | 'bad' | 'off'; word: string };
const HOST_STATE: Record<string, HostState> = {
  ok: { state: 'ok', word: 'Running' },
  attention: { state: 'warn', word: 'Needs a look' },
  unwell: { state: 'bad', word: 'Unwell' },
};
export const hostState = (state?: string): HostState => HOST_STATE[state ?? ''] ?? { state: 'off', word: 'Not known' };

/** No service has this name: a name starts with a letter or a number. */
const BACKUP = '/backup';

const percent = (value: number): { value: string; share: number } => ({ value: `${value}%`, share: value / 100 });

type Backup = NonNullable<NonNullable<CloudServer['reading']>['backup']>;
/** A copy nobody restored is "made", never "proven". */
export const backupState = ({ made_at, proven_at, newest_is_proven, failed }: Backup): HostState & { note: string } => {
  const made = made_at ? `Last copy ${formatRelativeTime(made_at)}` : 'No copy yet';
  const note = `${made} · ${proven_at ? `last one restored and checked ${formatRelativeTime(proven_at)}` : 'none restored to prove it'}`;
  if (failed) return { state: 'bad', word: failed === 'prove' ? 'Not restorable' : 'Failed', note };
  if (!made_at) return { state: 'bad', word: 'Never made', note };
  return newest_is_proven ? { state: 'ok', word: 'Proven', note } : { state: 'warn', word: 'Made', note };
};

function Server({ server, onChanged }: { server: CloudServer; onChanged: () => Promise<void> }): ReactElement {
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');
  const [said, setSaid] = useState('');
  const { name, reading, problem } = server;
  const host = hostState(reading?.state);

  const restart = (service: string): void => {
    if (!window.confirm(`Restart ${service} on ${name}? Whoever is using it is cut off for a few seconds. Your computer then asks for your password.`)) return;
    setBusy(service);
    setError('');
    api
      .restartServerService(name, service)
      .then(({ running, accepted }) => (!accepted || running !== true) && setError(!accepted ? `The server could not restart ${service}.` : running === false ? `${service} did not stay up.` : `${service} was restarted. Whether it runs is not known.`))
      .catch((err: unknown) => setError(err instanceof Error ? err.message : 'The server did not answer'))
      .then(onChanged)
      .finally(() => setBusy(''));
  };

  const backUp = (): void => {
    if (!window.confirm(`Make a new copy of ${name} now? It adds one and deletes none. Your computer then asks for your password.`)) return;
    setBusy(BACKUP);
    setError('');
    setSaid('');
    api
      .backupServer(name)
      .then(({ accepted }) => (accepted ? setSaid('The copy has started. Its date changes here when it is made.') : setError('The server could not start the copy.')))
      .catch((err: unknown) => setError(err instanceof Error ? err.message : 'The server did not answer'))
      .then(onChanged)
      .finally(() => setBusy(''));
  };
  const backup = reading?.backup ? backupState(reading.backup) : null;

  return (
    <Surface title={name} note={reading ? `Read ${formatRelativeTime(reading.read_at)}` : undefined} side={<StatePill state={host.state}>{host.word}</StatePill>}>
      {error && <div className="cc-alert kp-cloud-alert" role="alert">{error}</div>}
      {said && <p className="kp-sf-none" role="status">{said}</p>}
      {problem && <p className="kp-sf-none">{problem}</p>}
      {reading && (
        <>
          {reading.reasons.length > 0 && <p className="kp-sf-none">{reading.reasons.join(' ')}</p>}
          <div className="kp-sf-body">
            <div className="kp-sf-meters">
              {reading.memory_percent !== null && <Meter label="Memory" {...percent(reading.memory_percent)} />}
              {reading.disk_percent !== null && <Meter label="Disk" {...percent(reading.disk_percent)} />}
            </div>
          </div>
          <ul className="kp-sf-rows">
            {reading.services.map(({ name: service, running }) => (
              <SurfaceRow key={service} title={service}>
                <StatePill state={running ? 'ok' : running === null ? 'off' : 'bad'}>{running ? 'Running' : running === null ? 'Not known' : 'Stopped'}</StatePill>
                <button type="button" className={`cc-btn cc-btn-sm${running === false ? ' cc-btn-primary' : ''}`} disabled={busy !== ''} aria-label={`Restart ${service} on ${name}`} onClick={() => restart(service)}>
                  {busy === service && <Loader2 size={14} className="kp-spin" aria-hidden="true" />}
                  {busy === service ? 'Waiting for you…' : 'Restart'}
                </button>
              </SurfaceRow>
            ))}
            {backup && (
              <SurfaceRow title="Backup" note={backup.note} wrap>
                <StatePill state={backup.state}>{backup.word}</StatePill>
                <button type="button" className="cc-btn cc-btn-sm" disabled={busy !== ''} aria-label={`Back up ${name} now`} onClick={backUp}>
                  {busy === BACKUP && <Loader2 size={14} className="kp-spin" aria-hidden="true" />}
                  {busy === BACKUP ? 'Waiting for you…' : 'Back up now'}
                </button>
              </SurfaceRow>
            )}
          </ul>
        </>
      )}
    </Surface>
  );
}

export function CloudServers({ answer, onChanged }: { answer: CloudServersResponse; onChanged: () => Promise<void> }): ReactElement {
  if (answer.servers.length > 0) {
    return <>{answer.servers.map((server) => <Server key={server.name} server={server} onChanged={onChanged} />)}</>;
  }
  return (
    <Surface title="Your servers">
      <p className="kp-sf-none">
        {answer.problem ?? (answer.installed ? 'No server yet. Add the first one from a terminal, with your administrator password.' : 'The account that keeps the keys of your servers is not set up on this computer yet.')}
      </p>
    </Surface>
  );
}
