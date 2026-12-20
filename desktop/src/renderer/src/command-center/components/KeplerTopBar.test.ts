// @vitest-environment jsdom
// Visible text on a control has to be part of its accessible name (WCAG 2.5.3); the "⌘K" hint is a decoration of the label.
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { KeplerTopBar } from './KeplerTopBar';

describe('top bar search button', () => {
  it('keeps the shortcut hint out of the accessibility tree', () => {
    const html = renderToStaticMarkup(
      createElement(KeplerTopBar, {
        leftOpen: true,
        rightOpen: false,
        terminalOpen: false,
        browserOpen: false,
        centerMode: 'agent_thread',
        activePtyCount: 0,
        onExpandLeft: () => undefined,
        onToggleRight: () => undefined,
        onToggleTerminal: () => undefined,
        onToggleBrowser: () => undefined,
        onOpenPalette: () => undefined,
        onSetCenterMode: () => undefined,
      }),
    );
    expect(html).toMatch(/aria-label="Search commands, projects, and conversations"/);
    // The hint is drawn by CSS from data-keys, so it is not a text label that the accessible name would have to repeat.
    expect(html).toMatch(/<span[^>]*data-keys="⌘K"[^>]*aria-hidden="true"/);
    expect(html).not.toMatch(/>⌘K</);
  });
});

describe('top bar needs-you counter', () => {
  const render = (needsYou: number): string =>
    renderToStaticMarkup(
      createElement(KeplerTopBar, {
        leftOpen: true,
        rightOpen: false,
        terminalOpen: false,
        browserOpen: false,
        centerMode: 'agent_thread',
        activePtyCount: 0,
        needsYou,
        onOpenNeedsYou: () => undefined,
        onExpandLeft: () => undefined,
        onToggleRight: () => undefined,
        onToggleTerminal: () => undefined,
        onToggleBrowser: () => undefined,
        onOpenPalette: () => undefined,
        onSetCenterMode: () => undefined,
      }),
    );

  it('names itself with the count, so the words can give way on a phone', () => {
    const html = render(3);
    expect(html).toContain('aria-label="Needs you: 3"');
    expect(html).toContain('class="kp-topbar-needs-label">Needs you</span>');
  });

  it('is absent when nobody is waiting', () => {
    expect(render(0)).not.toContain('kp-topbar-needs');
  });
});
