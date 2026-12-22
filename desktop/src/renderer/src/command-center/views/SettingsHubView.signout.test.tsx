import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { SettingsHubView } from './SettingsHubView';

describe('settings sign out', () => {
  it('offers one Sign out, not one in the header and one in the menu', () => {
    const noop = () => undefined;
    const props = {
      activeTab: 'appearance',
      onTabChange: noop,
      desktop: true,
      organizationName: 'Org',
      currentUser: { id: 'u', name: 'Ada', email: 'a@example.test', role: 'owner' },
      themeId: 'dark',
      onSelectTheme: noop,
      projects: [],
      repositories: [],
      verticals: [],
      documents: [],
      memoryEntries: [],
      modelRoutes: [],
      members: [],
      integrations: [],
      policies: [],
      budgets: [],
      auditLogs: [],
      runtime: {},
      onOpenHerdrClis: noop,
      onLogout: noop,
      onRefresh: async () => undefined,
      onToast: noop,
    } as unknown as Parameters<typeof SettingsHubView>[0];
    for (const variant of ['page', 'dialog'] as const) {
      const html = renderToStaticMarkup(<SettingsHubView {...props} variant={variant} />);
      expect(html.match(/Sign out/g)?.length, variant).toBe(1);
    }
  });
});
