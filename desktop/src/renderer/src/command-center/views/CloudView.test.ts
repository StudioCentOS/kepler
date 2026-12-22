import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { Project } from '../../../../shared/commandCenter';
import { buildServers, CloudContent, usage } from './CloudView';

type Data = Parameters<typeof CloudContent>[0]['data'];
const data = {
  status: {
    status: 'ok', os: 'Debian', hostname: 'desk', kernel: 'k', uptime: 'up 2 hours', ip: '10.0.0.1', ram: '18Gi/31Gi', disk: '720G/952G', cpu: '4',
    arch: false, services: { docker: true, ssh: false, ufw: true, fail2ban: false }, username: 'admin',
  },
  resources: [], credentials: [], jobs: [],
  gcp: { configured: false, projects: [] },
  instances: { configured: false, instances: [] },
} as unknown as Data;
const projects = [
  { id: 'a', name: 'Shop', status: 'active', buildHost: 'build@host' },
  { id: 'b', name: 'Site', status: 'active', buildHost: 'build@host' },
  { id: 'c', name: 'Old', status: 'archived', buildHost: 'gone@host' },
  { id: 'd', name: 'Notes', status: 'active' },
] as unknown as Project[];

describe('the cloud page', () => {
  it('names the machine it read, and claims no provider and no value nobody set', () => {
    const html = renderToStaticMarkup(createElement(CloudContent, { data, projects }));
    expect(html).toContain('desk');
    expect(html).toContain('The machine Kepler runs on');
    expect(html).toContain('SSH off');
    for (const invented of ['OVH', 'archvps', 'nano', 'Italy', 'admin']) expect(html).not.toContain(invented);
  });

  it('lists each build server once, with the live projects that use it', () => {
    expect(buildServers(projects)).toEqual([{ host: 'build@host', projects: ['Shop', 'Site'] }]);
  });

  it('reads used and total across units, and shows no meter for a machine that did not say', () => {
    expect(usage('18Gi/31Gi')).toMatchObject({ value: '18 GB of 31 GB' });
    expect(usage('512M/1G')?.share).toBe(0.5);
    expect(usage('N/A')).toBeNull();
  });
});
