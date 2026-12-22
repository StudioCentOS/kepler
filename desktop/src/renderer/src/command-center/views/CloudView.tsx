import { useCallback, useEffect, useState, type ReactElement } from 'react';
import { RefreshCw } from 'lucide-react';
import type {
  CloudCredentialSummary,
  CloudDeployJob,
  CloudGcpInstancesResponse,
  CloudOvhStatus,
  CloudResource,
  GcpProjectsResponse,
  Project,
} from '../../../../shared/commandCenter';
import { api } from '../apiClient';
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
  status: CloudOvhStatus;
  resources: CloudResource[];
  credentials: CloudCredentialSummary[];
  gcp: GcpProjectsResponse;
  instances: CloudGcpInstancesResponse;
  jobs: CloudDeployJob[];
}

const jobState = (status: string): 'ok' | 'bad' | 'plain' =>
  /succe|done|complete/i.test(status) ? 'ok' : /fail|error/i.test(status) ? 'bad' : 'plain';

export function CloudContent({ data, projects }: { data: CloudData; projects: readonly Project[] }): ReactElement {
  const { status, resources, credentials, gcp, instances, jobs } = data;
  const memory = usage(status.ram);
  const disk = usage(status.disk);
  const servers = buildServers(projects);
  const services: Array<[string, boolean]> = [
    ['Docker', status.services.docker],
    ['SSH', status.services.ssh],
    ['Firewall', status.services.ufw],
    ['fail2ban', status.services.fail2ban],
  ];
  const google = gcp.configured || instances.configured || resources.length > 0 || credentials.length > 0;
  return (
    <>
      <Surface
        title={status.hostname}
        note={`The machine Kepler runs on · ${status.os} · ${status.cpu} cores · ${status.uptime}`}
        side={<StatePill state={status.status === 'ok' ? 'ok' : 'bad'}>{status.status === 'ok' ? 'Running' : status.status}</StatePill>}
      >
        <div className="kp-sf-body">
          <div className="kp-sf-meters">
            {memory && <Meter label="Memory" {...memory} />}
            {disk && <Meter label="Disk" {...disk} />}
          </div>
          <div className="kp-sf-pills">
            {services.map(([name, on]) => (
              <StatePill key={name} state={on ? 'ok' : 'off'}>{name} {on ? 'on' : 'off'}</StatePill>
            ))}
          </div>
        </div>
      </Surface>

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

      <Surface title="Google Cloud" side={!google && <StatePill state="off">Not connected</StatePill>}>
        {google ? (
          <ul className="kp-sf-rows">
            {gcp.projects.map((project) => (
              <SurfaceRow key={project.project_id} title={project.project_id} note="Project" />
            ))}
            {instances.instances.map((vm) => (
              <SurfaceRow key={`${vm.zone}/${vm.name}`} title={vm.name} note={[vm.machine_type, vm.zone, vm.external_ip].filter(Boolean).join(' · ')}>
                <StatePill state={vm.status === 'RUNNING' ? 'ok' : 'off'}>{vm.status.toLowerCase()}</StatePill>
              </SurfaceRow>
            ))}
            {resources.map((resource) => (
              <SurfaceRow key={resource.id} title={resource.name} note={[resource.provider.toUpperCase(), resource.resource_type, resource.region].filter(Boolean).join(' · ')}>
                <StatePill state="plain">{resource.status}</StatePill>
              </SurfaceRow>
            ))}
            {credentials.map((credential) => (
              <SurfaceRow key={credential.id} title={credential.name} note={`${credential.provider.toUpperCase()} key, sealed in the vault`} />
            ))}
          </ul>
        ) : (
          <p className="kp-sf-none">Nothing here until a Google Cloud service account is connected. Its projects and machines then show up on their own.</p>
        )}
      </Surface>

      <Surface title="Releases" note="What was put online from Kepler.">
        {jobs.length > 0 ? (
          <ul className="kp-sf-rows">
            {jobs.map((job) => (
              <SurfaceRow key={job.id} title={`${job.resource_name} · ${job.action}`} note={`${job.provider.toUpperCase()} · ${formatRelativeTime(job.created_at)}`}>
                <StatePill state={jobState(job.status)}>{job.status}</StatePill>
              </SurfaceRow>
            ))}
          </ul>
        ) : (
          <p className="kp-sf-none">No release yet.</p>
        )}
      </Surface>
    </>
  );
}

export function CloudView({ projects, onRefresh }: { projects: Project[]; onRefresh: () => Promise<void> }): ReactElement {
  const [data, setData] = useState<CloudData | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');

  const load = useCallback(async () => {
    setLoading(true);
    setError('');
    try {
      const [status, resources, credentials, gcp, deploys, instances] = await Promise.all([
        api.getCloudOvhStatus(),
        api.getCloudResources(),
        api.getCloudCredentials(),
        api.getCloudGcpProjects(),
        api.getCloudDeployJobs(),
        api.getCloudGcpInstances(),
      ]);
      setData({ status, resources: resources.resources, credentials, gcp, instances, jobs: deploys.jobs });
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Could not read the machines');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  return (
    <div className="kp-page-scroll">
      <div className="kp-view-page">
        <header className="kp-view-header">
          <div>
            <h1 className="kp-view-title">Cloud</h1>
            <p className="kp-view-subtitle">The machines your projects run and compile on.</p>
          </div>
          <div className="kp-view-actions">
            <button type="button" className="cc-btn cc-btn-sm" disabled={loading} onClick={() => void Promise.all([onRefresh(), load()])}>
              <RefreshCw size={14} aria-hidden="true" /> {loading ? 'Reading…' : 'Refresh'}
            </button>
          </div>
        </header>
        {error && <div className="cc-alert" role="alert">{error}</div>}
        {data && <CloudContent data={data} projects={projects} />}
      </div>
    </div>
  );
}
