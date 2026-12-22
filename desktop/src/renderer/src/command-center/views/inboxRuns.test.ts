import { readFileSync } from 'node:fs';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import { AutomationsView, type AutomationsViewProps } from './AutomationsView';

it('keeps past runs folded under what needs an answer, two lines each', () => {
  const props = {
    activeTab: 'approvals', inboxTab: 'queue', projects: [], repositories: [], missions: [], approvals: [], incidents: [], notifications: [],
    libraryHost: null, propertiesHost: null, currentUser: { id: 'u', role: 'owner' },
    runtime: { workflows: [], signals: [], mandates: [], daemonState: 'online' },
    runs: [{ id: 'r1', status: 'completed', startedAt: '2026-01-01T00:00:00Z', summary: 'A long goal' }],
    active: true,
  } as unknown as AutomationsViewProps;
  const html = renderToStaticMarkup(createElement(AutomationsView, props));
  expect(html).toContain('<details class="kp-sf kp-sf-past"><summary>Past runs of every project (1)</summary>');
  expect(html).toMatch(/kp-sf-row-main"><strong>A long goal/);
  const css = readFileSync(new URL('../components/surface.css', import.meta.url), 'utf8');
  expect(css).toMatch(/\.kp-sf-row-main strong \{[^}]*overflow: hidden;[^}]*-webkit-line-clamp: 2;/);
});
