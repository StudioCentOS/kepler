// @vitest-environment jsdom
// A `<div role="dialog" aria-modal="true">` only promises to be modal. Opened with a click, a
// dialog left focus on the button behind it and Tab walked into the page.
import { act, createElement, useState, type ReactElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { initialFocusTarget, inertOutside, useModalFocus } from './modalFocus';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  container = document.createElement('div');
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

function Dialog({ open, onClose }: { open: boolean; onClose: () => void }): ReactElement | null {
  const ref = useModalFocus<HTMLDivElement>(open);
  if (!open) return null;
  return createElement(
    'div',
    { ref, role: 'dialog', 'aria-modal': true, 'aria-label': 'A dialog' },
    createElement('button', { id: 'inside', onClick: onClose }, 'Close'),
  );
}

function Page(): ReactElement {
  const [open, setOpen] = useState(false);
  return createElement(
    'div',
    null,
    createElement('nav', { id: 'rail' }, createElement('button', { id: 'opener', onClick: () => setOpen(true) }, 'Settings')),
    createElement('main', { id: 'page' }, createElement('button', { id: 'behind' }, 'Behind')),
    createElement(Dialog, { open, onClose: () => setOpen(false) }),
  );
}

const dialog = (): HTMLElement | null => document.querySelector('[role="dialog"]');

describe('the focus of a dialog', () => {
  it('moves focus into the dialog and makes the page behind inert', () => {
    act(() => root.render(createElement(Page)));
    const opener = document.getElementById('opener') as HTMLButtonElement;
    act(() => opener.focus());
    act(() => opener.click());

    expect(dialog()).not.toBeNull();
    expect(dialog()?.contains(document.activeElement)).toBe(true);
    expect(document.getElementById('rail')?.hasAttribute('inert')).toBe(true);
    expect(document.getElementById('page')?.hasAttribute('inert')).toBe(true);
    expect(dialog()?.hasAttribute('inert')).toBe(false);
  });

  it('lifts the inert when it closes, and returns focus to the button that opened it', () => {
    act(() => root.render(createElement(Page)));
    const opener = document.getElementById('opener') as HTMLButtonElement;
    act(() => opener.focus());
    act(() => opener.click());
    act(() => (document.getElementById('inside') as HTMLButtonElement).click());

    expect(dialog()).toBeNull();
    expect(document.getElementById('rail')?.hasAttribute('inert')).toBe(false);
    expect(document.getElementById('page')?.hasAttribute('inert')).toBe(false);
    expect(document.activeElement).toBe(opener);
  });
});

describe('inertOutside', () => {
  it('leaves live regions and a stacked modal dialog usable, and undoes only what it set', () => {
    container.innerHTML = `
      <div id="page"></div>
      <div id="toast" role="status"></div>
      <div id="other"><div role="dialog" aria-modal="true"></div></div>
      <div id="already" inert></div>
      <div id="mine" role="dialog"><button id="b">b</button></div>`;
    const mine = document.getElementById('mine') as HTMLElement;
    const release = inertOutside(mine);

    expect(document.getElementById('page')?.hasAttribute('inert')).toBe(true);
    expect(document.getElementById('toast')?.hasAttribute('inert')).toBe(false);
    expect(document.getElementById('other')?.hasAttribute('inert')).toBe(false);
    release();
    expect(document.getElementById('page')?.hasAttribute('inert')).toBe(false);
    expect(document.getElementById('already')?.hasAttribute('inert')).toBe(true);
  });

  it('picks an autofocus field first, then the first control, then the dialog itself', () => {
    container.innerHTML = '<div id="d"><button id="a">a</button><input id="f" data-autofocus></div>';
    expect(initialFocusTarget(document.getElementById('d') as HTMLElement).id).toBe('f');
    container.innerHTML = '<div id="d"><button id="a">a</button></div>';
    expect(initialFocusTarget(document.getElementById('d') as HTMLElement).id).toBe('a');
    container.innerHTML = '<div id="d"><p>text</p></div>';
    expect(initialFocusTarget(document.getElementById('d') as HTMLElement).id).toBe('d');
  });
});
