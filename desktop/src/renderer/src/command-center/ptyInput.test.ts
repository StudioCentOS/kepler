// Keys typed in a terminal reach the program in the order they were typed.
import { expect, it, vi } from 'vitest';
import { connectWebPty } from './apiClient';

it('sends the keys one request at a time, in order', async () => {
  vi.stubGlobal('window', {});
  const arrived: string[] = [];
  let delay = 30;
  vi.stubGlobal('fetch', async (_url: string, init: RequestInit) => {
    if (!init.body) return new Response('');
    const { data } = JSON.parse(String(init.body)) as { data: string };
    await new Promise((done) => setTimeout(done, (delay -= 5)));
    arrived.push(data);
    return new Response('{"ok":true}', { status: 200, headers: { 'content-type': 'application/json' } });
  });
  const terminal = connectWebPty('t1', {});
  for (const key of 'finito') terminal.sendInput(key);
  await vi.waitFor(() => expect(arrived.join('')).toHaveLength(6));
  expect(arrived.join('')).toBe('finito');
  terminal.close();
  vi.unstubAllGlobals();
});
