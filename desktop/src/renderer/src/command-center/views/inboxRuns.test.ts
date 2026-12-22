import { readFileSync } from 'node:fs';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import { AutomationsView, type AutomationsViewProps } from './AutomationsView';

it('shows two lines of the goal of a run, which can be a whole message', () => {
  const props = {
    activeTab: 'approvals', inboxTab: 'queue', projects: [], repositories: [], missions: [], approvals: [], incidents: [], notifications: [],
    libraryHost: null, propertiesHost: null, currentUser: { id: 'u', role: 'owner' },
    runtime: { workflows: [], signals: [], mandates: [], daemonState: 'online' },
    runs: [{ id: 'r1', status: 'completed', startedAt: '2026-01-01T00:00:00Z', summary: 'A long goal' }],
    active: true,
  } as unknown as AutomationsViewProps;
  expect(renderToStaticMarkup(createElement(AutomationsView, props))).toMatch(/class="[^"]*cc-row-title--clip[^"]*"[^>]*>A long goal/);
  const css = readFileSync(new URL('../commandCenter.css', import.meta.url), 'utf8');
  expect(css).toMatch(/\.cc-row-title--clip \{[^}]*-webkit-line-clamp: 2;[^}]*overflow: hidden;/);
});
