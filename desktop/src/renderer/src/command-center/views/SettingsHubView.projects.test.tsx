import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import { SettingsHubView } from './SettingsHubView';

it('keeps what the page of a project held: its working branch and its repositories', () => {
  const props = {
    activeTab: 'projects',
    onTabChange: () => undefined,
    onProjectAction: () => undefined,
    focusedProjectId: 'p2',
    projects: [
      { id: 'p1', key: 'A', name: 'Alpha', status: 'active', environment: 'development', memberIds: [], updatedAt: '2026-01-01' },
      { id: 'p2', key: 'B', name: 'Beta', status: 'active', environment: 'development', memberIds: [], updatedAt: '2026-01-01', workBranch: 'harness', buildHost: 'builder' },
    ],
    repositories: [{ id: 'r', projectId: 'p2', fullName: 'local/beta', defaultBranch: 'main', syncStatus: 'synced', provider: 'local' }],
    tasks: [],
    documents: [],
    members: [],
    verticals: [],
    modelRoutes: [],
    runtime: { daemonState: 'online' },
  };
  const page = renderToStaticMarkup(<SettingsHubView {...(props as unknown as Parameters<typeof SettingsHubView>[0])} />);
  expect(page).toContain('Beta');
  expect(page).toContain('value="harness"');
  expect(page).toContain('value="builder"');
  expect(page).toContain('local/beta');
});
