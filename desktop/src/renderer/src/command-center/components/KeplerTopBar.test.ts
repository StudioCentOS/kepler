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
    expect(html).toMatch(/<span[^>]*data-keys="(?:⌘K|Ctrl K)"[^>]*aria-hidden="true"/);
    expect(html).not.toMatch(/>⌘K</);
  });
});

describe('top bar', () => {
  it('carries no needs-you counter: waiting work is counted once, on the Inbox', () => {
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
    expect(html).not.toContain('kp-topbar-needs');
    expect(html).not.toContain('Needs you');
  });
});
