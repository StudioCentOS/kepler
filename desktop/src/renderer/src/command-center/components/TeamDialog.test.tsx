// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { api } from '../apiClient';
import * as teamBuild from '../teamBuild';
import { TeamDialog } from './TeamDialog';

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});
afterEach(() => { vi.restoreAllMocks(); document.body.replaceChildren(); });

const fill = async (box: HTMLInputElement | HTMLSelectElement, value: string): Promise<void> => {
  await act(async () => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(box), 'value')?.set?.call(box, value);
    box.dispatchEvent(new Event(box instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true }));
  });
};

it('makes a project that lives on a server, and attaches nothing of this computer', async () => {
  const agent = (id: string, name: string, kind: string): unknown => ({ id, name, slug: id, type: kind, status: 'active', description: name });
  vi.spyOn(teamBuild, 'readShelf').mockResolvedValue({ agents: [agent('lead', 'Orchestrator', 'orchestrator'), agent('baker', 'Baker', 'specialist')], skills: [], plugins: [] } as never);
  vi.spyOn(teamBuild, 'leadOf').mockReturnValue('lead');
  vi.spyOn(teamBuild, 'buildTeam').mockResolvedValue(undefined as never);
  vi.spyOn(api, 'chatOptions').mockResolvedValue({ clis: [] } as never);
  vi.spyOn(api, 'terminalMachines').mockResolvedValue({ machines: [{ name: 'oven' }] } as never);
  vi.spyOn(api, 'getProjectTeam').mockResolvedValue({ members: [] } as never);
  vi.spyOn(api, 'createProject').mockResolvedValue({ project: { id: 'p1', name: 'Bread' } } as never);
  const attach = vi.spyOn(api, 'attachLocalRepository').mockResolvedValue(undefined as never);
  const update = vi.spyOn(api, 'updateProject').mockResolvedValue(undefined as never);
  const saved = vi.fn();
  const at = document.body.appendChild(document.createElement('div'));
  await act(async () => { createRoot(at).render(createElement(TeamDialog, { project: null, verticals: [], onClose: () => undefined, onSaved: saved })); });

  await act(async () => { at.querySelectorAll<HTMLInputElement>('input[type=radio]')[1]!.click(); });
  await fill(at.querySelector<HTMLInputElement>('input[placeholder=storefront]')!, 'Bread');
  await fill(at.querySelector<HTMLSelectElement>('.kp-team-fields select')!, 'oven');
  await fill(at.querySelector<HTMLInputElement>('input[placeholder="/home/me/shop"]')!, ' /srv/bread ');
  await act(async () => { [...at.querySelectorAll('button')].find((b) => b.textContent?.includes('Baker'))!.click(); });
  await act(async () => { at.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })); });

  expect(update).toHaveBeenCalledWith('p1', { home: { machine: 'oven', folder: '/srv/bread' } });
  expect(attach).not.toHaveBeenCalled();
  expect(saved).toHaveBeenCalledWith('p1');
});
