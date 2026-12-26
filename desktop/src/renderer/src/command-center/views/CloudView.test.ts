import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { Project } from '../../../../shared/commandCenter';
import { backupState, CloudServers } from '../components/CloudServers';
import { centsOf, CloudCosts, money } from '../components/CloudCosts';
import { isMoving, keyName } from '../components/CloudMachines';
import { PriceCard, specOf, withProfile, type MachineDraft } from '../components/NewMachine';
import { buildServers, CloudContent, usage } from './CloudView';

type Data = Parameters<typeof CloudContent>[0]['data'];
const data = {
  status: {
    status: 'ok', reasons: [], read_at: '2026-01-01T00:00:00Z', os: 'Debian', hostname: 'desk', kernel: 'k', uptime: 'up 2 hours', ip: '10.0.0.1', ram: '18Gi/31Gi', disk: '720G/952G', cpu: '4',
    arch: false, services: { docker: true, ssh: false, ufw: true, fail2ban: false }, username: 'admin',
  },
  servers: null, costs: null, credentials: [], jobs: [],
  instances: { configured: false, problem: null, instances: [] },
} as unknown as Data;
const projects = [
  { id: 'a', name: 'Shop', status: 'active', buildHost: 'build@host' },
  { id: 'b', name: 'Site', status: 'active', buildHost: 'build@host' },
  { id: 'c', name: 'Old', status: 'archived', buildHost: 'gone@host' },
  { id: 'd', name: 'Notes', status: 'active' },
] as unknown as Project[];

describe('the cloud page', () => {
  it('names the machine it read, and claims no provider and no value nobody set', () => {
    const html = renderToStaticMarkup(createElement(CloudContent, { data, projects, canSpend: true, onChanged: async () => undefined }));
    expect(html).toContain('desk');
    expect(html).toContain('The machine Kepler runs on');
    expect(html).toContain('SSH off');
    for (const invented of ['OVH', 'archvps', 'nano', 'Italy', 'admin']) expect(html).not.toContain(invented);
  });

  it('says that it does not know, and why a machine is unwell', () => {
    const status = { ...data.status, status: 'unwell', reasons: ['The disk is 97% full.'], services: { ...data.status.services, ufw: null } };
    const html = renderToStaticMarkup(createElement(CloudContent, { data: { ...data, status }, projects }));
    expect(html).toContain('Unwell');
    expect(html).toContain('The disk is 97% full.');
    expect(html).toContain('Firewall not known');
    expect(html).not.toContain('Firewall on');
  });

  it('calls a copy proven only when that very copy was restored', () => {
    const day = '2026-01-01T00:00:00Z';
    const copy = { made_at: day, proven_at: day, newest_is_proven: true, failed: null };
    expect(backupState(copy).word).toBe('Proven');
    expect(backupState({ ...copy, newest_is_proven: false }).word).toBe('Made');
    expect(backupState({ ...copy, failed: 'prove' }).state).toBe('bad');
    expect(backupState({ made_at: null, proven_at: null, newest_is_proven: false, failed: null }).word).toBe('Never made');
  });

  it('shows a server that does not answer as not known, with the reason and no button', () => {
    const reading = { read_at: '2026-01-01T00:00:00Z', state: 'unwell', reasons: ['mailer is stopped.'], disk_percent: 71, memory_percent: null, firewall: null, services: [{ name: 'mailer', running: false }], backup: { made_at: '2026-01-01T00:00:00Z', proven_at: null, newest_is_proven: false, failed: null } };
    const servers = [{ name: 'app-1', reading, problem: null }, { name: 'web-1', reading: null, problem: 'Connection timed out' }];
    const html = renderToStaticMarkup(createElement(CloudServers, { answer: { installed: true, problem: null, servers }, onChanged: async () => undefined }));
    const [first, second] = html.split('aria-label="web-1"');
    expect(first).toContain('Restart mailer on app-1');
    expect(first).toContain('mailer is stopped.');
    expect(first).toContain('Back up app-1 now');
    expect(first).not.toContain('Proven');
    expect(second).toContain('Not known');
    expect(second).toContain('Connection timed out');
    expect(second).not.toContain('<button');
  });

  it('keeps a written price, a read figure and an estimate apart, and never says zero for not known', () => {
    const costs = (google: Parameters<typeof CloudCosts>[0]['costs']['google']): string =>
      renderToStaticMarkup(createElement(CloudCosts, { servers: [], costs: { servers: [{ name: 'app-1', monthly_cents: 1299, currency: 'EUR', entered_at: '2026-01-01T00:00:00Z' }], google } }));
    const export_table = 'p.d.gcp_billing_export_v1_X';
    const read = { export_table, month: '2026-01', spent: [{ currency: 'EUR', cents: 500, covers_until: '2026-01-10T12:00:00Z', estimate_cents: 1500 }], read_at: '2026-01-10T00:00:00Z', old: true, problem: null };
    expect(costs(read)).toContain('€12.99 a month');
    expect(costs(read)).toContain('Our estimate for the whole month: €15.00');
    expect(costs(read)).toContain('Old figure');
    expect(costs(null)).toContain('is not connected');
    const failed = costs({ ...read, month: null, spent: [], read_at: null, old: false, problem: 'Access Denied' });
    expect(failed).toContain('Access Denied');
    expect(failed).toContain('Not known');
    for (const html of [costs(null), failed]) expect(html).not.toContain('€0');
  });

  it('reads a price with a comma or a point, and nothing else', () => {
    expect([centsOf('12'), centsOf('12,5'), centsOf(' 12.99 ')]).toEqual([1200, 1250, 1299]);
    for (const text of ['', '-1', '1.234', '1e3', 'free', '1,000.00']) expect(centsOf(text)).toBeNull();
    expect(money(5, 'EUR')).toBe('€0.05');
  });

  it('lists each build server once, with the live projects that use it', () => {
    expect(buildServers(projects)).toEqual([{ host: 'build@host', projects: ['Shop', 'Site'] }]);
  });

  it('reads used and total across units, and shows no meter for a machine that did not say', () => {
    expect(usage('18Gi/31Gi')).toMatchObject({ value: '18 GB of 31 GB' });
    expect(usage('512M/1G')?.share).toBe(0.5);
    expect(usage('N/A')).toBeNull();
  });

  const machine = { project: 'p-one', name: 'render-one', zone: 'europe-west4-a', status: 'RUNNING', machine_type: 'n1-standard-8', internal_ip: null, external_ip: null, creation_timestamp: null, gpu: 'nvidia-tesla-t4', stops_at: null };
  const page = (canSpend: boolean): string =>
    renderToStaticMarkup(createElement(CloudContent, {
      data: { ...data, credentials: [{ id: 'k', provider: 'gcp', name: 'p-one' }] as Data['credentials'], instances: { configured: true, problem: 'Google did not list p-two', instances: [machine] } },
      projects, canSpend, onChanged: async () => undefined,
    }));

  it('lets only who governs make, stop or delete a machine, and says why a list is not whole', () => {
    for (const word of ['New machine', 'Stop render-one', 'Delete render-one', 'Disconnect']) {
      expect(page(true)).toContain(word);
      expect(page(false)).not.toContain(word);
    }
    expect(page(false)).toContain('n1-standard-8 · T4 · europe-west4-a');
    expect(page(false)).toContain('Google did not list p-two');
  });

  it('looks again while a machine is on its way, and stops when it is there', () => {
    const made = { name: 'render-one', project: 'p-one', zone: 'z', status: 'running' as const, open_with: null };
    expect(isMoving([], made)).toBe(true);
    expect(isMoving([machine], made)).toBe(false);
    expect(isMoving([{ ...machine, status: 'STOPPING' }], null)).toBe(true);
    expect(isMoving([], null)).toBe(false);
  });

  it('takes only the key of a service account', () => {
    expect(keyName(JSON.stringify({ type: 'service_account', project_id: 'p-one', private_key: 'x' }))).toBe('p-one');
    for (const other of ['', 'words', '[]', 'null', JSON.stringify({ type: 'authorized_user', project_id: 'p-one' })]) expect(keyName(other)).toBe('');
  });
});

describe('a new machine', () => {
  const draft: MachineDraft = { name: '', zone: 'europe-west4-a', machineType: 'e2-medium', image: 'i', diskGb: '50', diskType: 'pd-balanced', gpu: '', gpuCount: '1', spot: false, hours: '4', publicAddress: true, sshKey: '', profile: '' };

  it('has a price only when it is whole, and stops by itself unless the field is emptied', () => {
    expect(specOf(draft, 'p-one')).toMatchObject({ stop_after_hours: 4, public_address: true });
    expect(specOf({ ...draft, hours: '' }, 'p-one')).not.toHaveProperty('stop_after_hours');
    for (const part of [{ zone: '' }, { machineType: '' }, { image: '' }, { diskGb: '5' }, { hours: '0' }]) expect(specOf({ ...draft, ...part }, 'p-one')).toBeNull();
  });

  it('takes machine, GPU, disk and system from a ready setup', () => {
    const setup = { id: 'c', name: 'C', description: '', machine_type: 'n1-standard-8', gpu: 'nvidia-tesla-t4', disk_gb: 150, disk_type: 'pd-balanced', image: 'arch', port: 8188 };
    expect(specOf(withProfile(draft, setup), 'p-one')).toMatchObject({ machine_type: 'n1-standard-8', gpu: 'nvidia-tesla-t4', disk_gb: 150, image: 'arch', profile: 'c' });
  });

  it('shows the most it can cost before it stops', () => {
    const price = { currency: 'EUR', hourly: 0.73, monthly: 532.9, until_stop: 2.92, lines: [{ label: 'Machine', hourly: 0.73 }], not_counted: ['taxes'] };
    const html = renderToStaticMarkup(createElement(PriceCard, { price }));
    expect(html).toContain('2.92');
    expect(html).toContain('Not counted: taxes');
  });
});
