import { useCallback, useEffect, useState, type ReactElement } from 'react';
import { RefreshCw } from 'lucide-react';
import type {
  CloudCosts as Costs,
  CloudCredentialSummary,
  CloudDeployJob,
  CloudGcpInstancesResponse,
  CloudOvhStatus,
  CloudServersResponse,
  Project,
} from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { requestPage } from '../appRequests';
import { CLOUD_PLUGIN, isPluginOn } from '../ownPlugins';
import { CloudCosts } from '../components/CloudCosts';
import { CloudMachines } from '../components/CloudMachines';
import { CloudServers, hostState } from '../components/CloudServers';
import { formatRelativeTime } from '../agentManagerHelpers';
import { Meter, StatePill, Surface, SurfaceRow } from '../components/Surface';

const UNITS: Record<string, number> = { '': 1, K: 1, M: 2, G: 3, T: 4, P: 5 };

function size(text: string): number {
  const match = /^([\d.]+)\s*([KMGTP]?)/.exec(text.trim());
  return match ? Number(match[1]) * 1024 ** UNITS[match[2]] : NaN;
}

/** `18Gi/31Gi` as the words and the share of a meter; nothing when the machine did not say. */
export function usage(raw: string): { value: string; share: number } | null {
  const [used, total] = raw.split('/');
  const share = size(used ?? '') / size(total ?? '');
  if (!Number.isFinite(share)) return null;
  const words = (part: string): string => part.trim().replace(/^([\d.]+)([KMGTP])i?$/, '$1 $2B');
  return { value: `${words(used)} of ${words(total)}`, share };
}

/** The servers that compile, each with the projects that use it. */
export function buildServers(projects: readonly Project[]): Array<{ host: string; projects: string[] }> {
  const hosts = new Map<string, string[]>();
  for (const project of projects) {
    if (project.buildHost && project.status !== 'archived') hosts.set(project.buildHost, [...(hosts.get(project.buildHost) ?? []), project.name]);
  }
  return [...hosts].map(([host, names]) => ({ host, projects: names }));
}

interface CloudData {
  /** Nothing for a role that does not govern the servers. */
  servers: CloudServersResponse | null;
  /** Comes after the rest: Google can take long to say what was spent. */
  costs?: Costs | null;
  status: CloudOvhStatus;
  credentials: CloudCredentialSummary[];
  instances: CloudGcpInstancesResponse;
  jobs: CloudDeployJob[];
}

const jobState = (status: string): 'ok' | 'bad' | 'plain' =>
  /succe|done|complete/i.test(status) ? 'ok' : /fail|error/i.test(status) ? 'bad' : 'plain';

export function CloudContent({ data, projects, canSpend, onChanged }: { data: CloudData; projects: readonly Project[]; canSpend: boolean; onChanged: () => Promise<void> }): ReactElement {
  const { status, servers: others, costs, credentials, instances, jobs } = data;
  const memory = usage(status.ram);
  const disk = usage(status.disk);
  const servers = buildServers(projects);
  const services: Array<[string, boolean | null]> = [
    ['Docker', status.services.docker],
    ['SSH', status.services.ssh],
    ['Firewall', status.services.ufw],
    ['fail2ban', status.services.fail2ban],
  ];
  const host = hostState(status.status);
  return (
    <>
      <Surface
        title={status.hostname}
        note={`The machine Kepler runs on · ${status.os} · ${status.cpu} cores · ${status.uptime} · read ${formatRelativeTime(status.read_at)}`}
        side={<StatePill state={host.state}>{host.word}</StatePill>}
      >
        {status.reasons.length > 0 && <p className="kp-sf-none">{status.reasons.join(' ')}</p>}
        <div className="kp-sf-body">
          <div className="kp-sf-meters">
            {memory && <Meter label="Memory" {...memory} />}
            {disk && <Meter label="Disk" {...disk} />}
          </div>
          <div className="kp-sf-pills">
            {services.map(([name, on]) => (
              <StatePill key={name} state={on ? 'ok' : on === null ? 'plain' : 'off'}>{name} {on === null ? 'not known' : on ? 'on' : 'off'}</StatePill>
            ))}
          </div>
        </div>
      </Surface>

      {others && <CloudServers answer={others} onChanged={onChanged} />}

      <Surface title="Build servers" note="Where Rust is compiled. Each project chooses its own in Settings, Projects.">
        {servers.length > 0 ? (
          <ul className="kp-sf-rows">
            {servers.map((server) => (
              <SurfaceRow key={server.host} title={server.host} note={`Used by ${server.projects.join(', ')}`} />
            ))}
          </ul>
        ) : (
          <p className="kp-sf-none">No project uses one: Rust is compiled on this machine.</p>
        )}
      </Surface>

      <CloudMachines instances={instances} credentials={credentials} canSpend={canSpend} onChanged={onChanged} />

      {costs && <CloudCosts costs={costs} servers={[status.hostname, ...(others?.servers ?? []).map(({ name }) => name)]} />}

      <Surface title="History" note="Machines made, stopped or deleted from Kepler, and what was put online.">
        {jobs.length > 0 ? (
          <ul className="kp-sf-rows">
            {jobs.map((job) => (
              <SurfaceRow key={job.id} title={`${job.resource_name}, ${job.action}`} note={`${job.provider.toUpperCase()} · ${formatRelativeTime(job.created_at)}`}>
                <StatePill state={jobState(job.status)}>{job.status}</StatePill>
              </SurfaceRow>
            ))}
          </ul>
        ) : (
          <p className="kp-sf-none">Nothing yet.</p>
        )}
      </Surface>
    </>
  );
}

export function CloudView({ projects, canSpend, onRefresh }: { projects: Project[]; canSpend: boolean; onRefresh: () => Promise<void> }): ReactElement {
  const [data, setData] = useState<CloudData | null>(null);
  const [costs, setCosts] = useState<Costs | null>(null);
  const [off, setOff] = useState(false);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');

  const load = useCallback(async () => {
    setLoading(true);
    setError('');
    try {
      const { plugins } = await api.getStorePlugins();
      const on = isPluginOn(plugins, CLOUD_PLUGIN);
      setOff(!on);
      if (!on) return;
      if (canSpend) {
        void api.getCloudCosts().then(setCosts, (err: unknown) => setError(`Costs: ${err instanceof Error ? err.message : 'no answer'}`));
      }
      const [status, credentials, deploys, instances, servers] = await Promise.all([
        api.getCloudOvhStatus(),
        api.getCloudCredentials(),
        api.getCloudDeployJobs(),
        api.getCloudGcpInstances(),
        canSpend ? api.getCloudServers() : null,
      ]);
      setData({ status, servers, credentials, instances, jobs: deploys.jobs });
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Could not read the machines');
    } finally {
      setLoading(false);
    }
  }, [canSpend]);

  useEffect(() => {
    void load();
  }, [load]);

  return (
    <div className="kp-page-scroll">
      <div className="kp-view-page">
        <header className="kp-view-header">
          <div>
            <h1 className="kp-view-title">Cloud</h1>
            <p className="kp-view-subtitle">The machines your projects run and compile on, and the ones you rent.</p>
          </div>
          <div className="kp-view-actions">
            <button type="button" className="cc-btn cc-btn-sm" disabled={loading} onClick={() => void Promise.all([onRefresh(), load()])}>
              <RefreshCw size={14} aria-hidden="true" /> {loading ? 'Reading…' : 'Refresh'}
            </button>
          </div>
        </header>
        {error && <div className="cc-alert" role="alert">{error}</div>}
        {off ? (
          <Surface title="The Cloud plugin is off">
            <p className="kp-sf-none">It makes machines on Google Cloud, with or without a GPU, and shows what they cost. Install it to have this page in the sidebar.</p>
            <div className="kp-sf-line"><button type="button" className="cc-btn cc-btn-sm cc-btn-primary" onClick={() => requestPage('plugins', 'cloud')}>Open the Market</button></div>
          </Surface>
        ) : (
          data && <CloudContent data={{ ...data, costs }} projects={projects} canSpend={canSpend} onChanged={load} />
        )}
      </div>
    </div>
  );
}
