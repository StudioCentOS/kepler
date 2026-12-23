import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import type { ModelRoute } from '../../../../shared/commandCenter';
import { ModelRoutesPanel } from './ModelRoutesPanel';

const noop = (): void => undefined;
const route = (over: Partial<ModelRoute>): ModelRoute => ({ id: 'r', name: 'Route', provider: 'p', modelId: 'm', enabled: true, configured: true, ...over }) as ModelRoute;
const page = (routes: ModelRoute[]): string =>
  renderToStaticMarkup(createElement(ModelRoutesPanel, { routes, onAdd: noop, onTest: noop, onToggle: noop, onDelete: noop }));

it('never calls ready a route with no model behind it', () => {
  const html = page([route({ configured: false, modelId: 'unconfigured-fast-reasoning' })]);
  expect(html).toContain('Not connected');
  expect(html).not.toContain('unconfigured-fast-reasoning');
  expect(html).not.toMatch(/Ready|is-ok/);
});

it('puts a connected model first, with its state', () => {
  const html = page([route({ id: 'x', name: 'Later', configured: false }), route({ name: 'Mine' })]);
  expect(html.indexOf('Mine')).toBeLessThan(html.indexOf('Later'));
  expect(html).toContain('is-ok');
});
