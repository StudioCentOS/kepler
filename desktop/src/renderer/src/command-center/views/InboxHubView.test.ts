// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Approval, ClosedLoopWorkflow, HerdrSession, Project, Task, TeamNotification, UserPublic } from '../../../../shared/commandCenter';
import { needsYouEntries } from '../needsYou';

const { decideApproval, confirmChatAction } = vi.hoisted(() => ({ decideApproval: vi.fn(), confirmChatAction: vi.fn() }));
vi.mock('../apiClient', () => ({ api: { decideApproval, confirmChatAction } }));

const { InboxHubView } = await import('./InboxHubView');

const user = { id: 'u1', name: 'Ada', role: 'owner', email: 'ada@example.test', organizationId: 'o1', teamIds: [], status: 'active', createdAt: '2026-01-01T00:00:00Z' } as unknown as UserPublic;
const projects = [{ id: 'p1', key: 'KEP', name: 'Kepler' }] as unknown as Project[];
const approval = { id: 'a1', title: 'Deploy API', type: 'deployment', resource: 'prod', requesterName: 'Mara', requesterType: 'agent', riskLevel: 'high', context: '', rationale: '', evidence: [], status: 'pending', createdAt: '2026-12-14T01:00:00Z' } as unknown as Approval;
const workflow = { id: 'w1', title: 'Fix CI', currentStage: 'awaiting_authorization', repositoryFullName: 'autcir/kepler', approvalId: 'a1', stageHistory: [], updatedAt: '2026-12-14T01:05:00Z' } as unknown as ClosedLoopWorkflow;
const task = (id: string, key: string, status: Task['status']): Task => ({
  id,
  key,
  title: `Task ${key}`,
  description: '',
  projectId: 'p1',
  status,
  priority: 'medium',
  dependencyTaskIds: [],
  linkedRunIds: [],
  evidence: [],
  events: [],
  createdBy: 'u1',
  createdAt: '2026-12-14T00:00:00Z',
  updatedAt: '2026-12-14T02:00:00Z',
});
const session = (id: string, state: HerdrSession['state']) =>
  ({ id, title: `Session ${id}`, state, projectId: 'p1', cliId: 'claude-code', cliName: 'Claude Code', workingDirectory: '/work', terminalBuffer: [], executionMode: 'live_herdr_cli', updatedAt: '2026-12-14T03:00:00Z' }) as unknown as HerdrSession;

let host: HTMLDivElement;
let root: Root;
const onRefresh = vi.fn(async () => undefined);
const onRefreshMission = vi.fn(async () => undefined);
const onOpenTask = vi.fn();
const onToast = vi.fn();

const runtime = {
  busy: false,
  canApprove: true,
  workflows: [workflow],
  pendingActions: [{ turnId: 'turn', index: 1, title: 'Release: Ship 2.0', detail: 'All is green', projectId: 'p1', conversationId: 'p1', createdAt: '2026-12-14T04:00:00Z' }],
  signals: [],
  herdrSessions: [session('s1', 'awaiting_input'), session('s2', 'disconnected'), session('s3', 'running')],
  onRefreshMission,
  onOpenMissionItem: vi.fn(),
  onAuthorizeWorkflow: vi.fn(async () => undefined),
  onOpenMandates: vi.fn(),
} as never;

const render = async (notifications: TeamNotification[] = []): Promise<void> => {
  act(() =>
    root.render(
      createElement(InboxHubView, {
        activeTab: 'queue',
        onTabChange: () => undefined,
        approvals: [approval],
        incidents: [],
        notifications,
        projects,
        tasks: [task('t1', 'KEP-1', 'blocked'), task('t2', 'KEP-2', 'in_review'), task('t3', 'KEP-3', 'in_progress')],
        currentUser: user,
        runtime,
        onRefresh,
        onOpenTask,
        onToast,
      }),
    ),
  );
  await settle();
};

const settle = async (): Promise<void> => {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
};

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

beforeEach(() => {
  decideApproval.mockReset();
  decideApproval.mockResolvedValue({ approval: { ...approval, status: 'approved' } });
  onRefresh.mockClear();
  onRefreshMission.mockClear();
  onOpenTask.mockClear();
  onToast.mockClear();
  host = document.createElement('div');
  document.body.append(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe('Needs you queue', () => {
  it('holds what only a person decides, and nothing else', () => {
    const other = { ...approval, id: 'a2', type: 'plan' } as Approval;
    const done = { ...approval, id: 'a3', status: 'approved' } as Approval;
    const asked = { turnId: 'turn', index: 0, title: 'Money: Renew', detail: '', projectId: 'p1', createdAt: '2026-12-14T04:00:00Z' };
    const entries = needsYouEntries([approval, other, done], projects, [asked]);
    expect(entries.map((entry) => entry.id)).toEqual(['turn:0', 'a1']);
  });

  it('holds what an agent asks to do in the browser, and says how long it waits', () => {
    const click = { ...approval, id: 'b1', type: 'access_change', title: 'Browser: click "Order"', requesterType: 'agent', requesterName: 'Browser', resource: 'https://shop.example/' } as Approval;
    const person = { ...click, id: 'b2', requesterType: 'user' } as Approval;
    const entries = needsYouEntries([approval, click, person], projects);
    expect(entries.map(({ id }) => id)).toEqual(['b1', 'a1']);
    expect(entries[0].detail).toBe('https://shop.example/ · it waits five minutes for you');
  });

  it('renders one Needs you tab, shows context and approves a pending approval', async () => {
    await render();
    const tabs = host.querySelector('[role="tablist"][aria-label="Inbox sections"]')!;
    expect(tabs.textContent).toContain('Needs you');
    expect(tabs.textContent).toContain('Alerts');
    expect(tabs.textContent).toContain('Incidents');
    const queue = host.querySelector('[aria-label="Needs you"]')!;
    expect(queue.textContent).toContain('Deploy API');
    for (const work of ['KEP-1', 'Session s1', 'Fix CI']) expect(queue.textContent).not.toContain(work);

    const approve = [...queue.querySelectorAll('button')].find((button) => button.textContent?.includes('Approve'))!;
    act(() => approve.click());
    await settle();
    expect(decideApproval).toHaveBeenCalledWith('a1', { decision: 'approved' });
    expect(onRefresh).toHaveBeenCalled();
    expect(onRefreshMission).toHaveBeenCalled();
    expect(onToast).toHaveBeenCalledWith('Approval approved');
  });

  it('lists what a lead asks with its project, and sends the answer', async () => {
    confirmChatAction.mockResolvedValue({ ok: true, message: 'No. The lead knows and goes on.' });
    await render();
    const row = [...host.querySelectorAll('.kp-needs-you-row')].find((item) => item.textContent?.includes('Ship 2.0'))!;
    expect(row.textContent).toContain('Kepler · All is green');
    act(() => [...row.querySelectorAll('button')].find((button) => button.textContent?.includes('No'))!.click());
    await settle();
    expect(confirmChatAction).toHaveBeenCalledWith('turn', 1, 'cancel');
    expect(onToast).toHaveBeenCalledWith('No. The lead knows and goes on.');
  });
});
