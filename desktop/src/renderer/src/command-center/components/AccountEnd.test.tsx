// @vitest-environment jsdom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { api } from '../apiClient';
import { AccountEnd } from './AccountEnd';

let host: HTMLDivElement;
let root: Root;
const gone = vi.fn();
const button = (label: string) =>
  [...host.querySelectorAll('button')].filter((item) => item.textContent === label).at(-1) as HTMLButtonElement;
const write = (text: string) => act(async () => {
  const input = host.querySelector('input') as HTMLInputElement;
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(input, text);
  input.dispatchEvent(new Event('input', { bubbles: true }));
});

describe('deleting the account', () => {
  beforeEach(async () => {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    gone.mockReset();
    host = document.body.appendChild(document.createElement('div'));
    root = createRoot(host);
    await act(async () => root.render(<AccountEnd email="ada@example.test" onGone={gone} />));
    await act(async () => button('Delete account').click());
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
    vi.restoreAllMocks();
  });

  it('waits for the address of the account, then signs out', async () => {
    const call = vi.spyOn(api, 'deleteAccount').mockResolvedValue({ workspacesDeleted: 1, workspacesKept: 0 });
    expect(button('Delete account').disabled).toBe(true);
    await write('someone@example.test');
    expect(button('Delete account').disabled).toBe(true);
    await write('Ada@example.test');
    await act(async () => button('Delete account').click());
    expect(call).toHaveBeenCalledWith('Ada@example.test');
    expect(gone).toHaveBeenCalledOnce();
  });

  it('shows why it was refused and stays signed in', async () => {
    vi.spyOn(api, 'deleteAccount').mockRejectedValue(new Error('You are the only owner of Studio.'));
    await write('ada@example.test');
    await act(async () => button('Delete account').click());
    expect(host.querySelector('[role=alert]')?.textContent).toBe('You are the only owner of Studio.');
    expect(gone).not.toHaveBeenCalled();
  });
});
