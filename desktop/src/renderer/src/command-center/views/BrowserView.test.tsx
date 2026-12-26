// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { BrowserPluginState } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { BrowserView } from './BrowserView';

vi.mock('../ownPlugins', async (original) => ({ ...(await original<typeof import('../ownPlugins')>()), isPluginOn: () => true }));

const state = (more: Partial<BrowserPluginState>): BrowserPluginState => ({
  level: 'look', sites: ['example.com'], cookies: [], account: null, accounts: [], open: false, url: '', title: '', steps: [], ...more,
});

let root: Root;
let host: HTMLElement;

async function show(now: BrowserPluginState): Promise<void> {
  vi.spyOn(api, 'getStorePlugins').mockResolvedValue({ plugins: [] } as never);
  vi.spyOn(api, 'getBrowser').mockResolvedValue(now);
  await act(async () => { root.render(createElement(BrowserView, { canChoose: true })); });
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
  host = document.body.appendChild(document.createElement('div'));
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => { root.unmount(); });
  host.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('BrowserView', () => {
  it('says nothing of accounts on a machine without them', async () => {
    await show(state({}));
    expect(host.querySelectorAll('input[name=browser-account]')).toHaveLength(0);
    expect(host.querySelector('#browser-cookies')).not.toBeNull();
  });

  it('starts from nobody and keeps the account a person picks', async () => {
    const save = vi.spyOn(api, 'setBrowser').mockResolvedValue({ ok: true });
    await show(state({ accounts: ['work', 'home'] }));
    const choices = [...host.querySelectorAll<HTMLInputElement>('input[name=browser-account]')];
    expect(choices.map((choice) => choice.checked)).toEqual([true, false, false]);
    await act(async () => { choices[1]!.click(); });
    expect(save).toHaveBeenCalledWith('look', ['example.com'], 'work');
  });

  it('changes the level without losing the account, and asks for no cookies', async () => {
    const save = vi.spyOn(api, 'setBrowser').mockResolvedValue({ ok: true });
    await show(state({ accounts: ['work'], account: 'work' }));
    expect(host.querySelector('#browser-cookies')).toBeNull();
    expect(host.textContent).toContain('Opens as work');
    await act(async () => { host.querySelectorAll<HTMLInputElement>('input[name=browser-level]')[1]!.click(); });
    expect(save).toHaveBeenCalledWith('ask', ['example.com'], 'work');
  });
});
