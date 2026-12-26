import { expect, test } from 'vitest';
import type { Agent, AgentRun, HerdrSession, Project, Repository, Task } from '../../../shared/commandCenter';
import { attentionRank, agentNews, agentRows, newsText, projectState, sessionAttention, taskAttention } from './agentStatus';

const now = Date.parse('2026-01-02T12:00:00Z');
const projects = [{ id: 'p', name: 'shop' }] as Project[];
const repositories = [{ id: 'r', projectId: 'p', localPath: '/work/shop' }] as Repository[];
const session = (id: string, state: string, extra: object = {}): HerdrSession =>
  ({ id, state, title: id, cliName: 'Claude Code', projectId: 'p', workingDirectory: '/elsewhere', ...extra }) as unknown as HerdrSession;

test('terminals and tasks fall into the states Herdr uses', () => {
  const rows = agentRows(
    [session('ask', 'awaiting_input'), session('run', 'running'), session('gone', 'stopped')],
    [{ id: 't', key: 'SHOP-1', title: 'Fix', projectId: 'p', status: 'in_review', assigneeAgentId: 'a', updatedAt: '2026-01-02T11:00:00Z' } as Task],
    projects,
    repositories,
    [],
    now,
  );

  expect(rows.map((r) => [r.key, r.state])).toEqual([['t', 'needs_you'], ['ask', 'needs_you'], ['run', 'working']]);
  expect(projectState(rows, 'p')).toBe('needs_you');
});

test('a card that no agent took is not an agent at work', () => {
  const card = (id: string, extra: object): Task => ({ id, key: id, title: id, projectId: 'p', status: 'in_progress', updatedAt: '2026-01-02T11:00:00Z', linkedRunIds: [], ...extra }) as unknown as Task;
  const cards = [card('roadmap', {}), card('closed', { status: 'done' }), card('stuck', { status: 'blocked' }), card('stopped', { status: 'blocked', blockedBy: 'worker' }), card('merged', { status: 'in_review' }), card('taken', { controlPlaneTaskId: 'x' }), card('given', { assigneeAgentId: 'a' })];

  expect(agentRows([], cards, projects, repositories, [], now).map((r) => r.key).sort()).toEqual(['given', 'stuck', 'taken']);
});

test('the shared vocabulary covers sessions and maps task statuses without renaming them', () => {
  expect(sessionAttention('awaiting_input')).toBe('needs_you');
  expect(sessionAttention('running')).toBe('working');
  expect(sessionAttention('disconnected')).toBe('waiting');
  expect(sessionAttention('completed')).toBe('done');
  expect(sessionAttention('idle')).toBe('idle');
  expect(sessionAttention('stopped')).toBeNull();
  expect(['in_review', 'blocked'].map((status) => taskAttention(status))).toEqual(['needs_you', 'needs_you']);
  expect(taskAttention('in_progress')).toBe('working');
  expect(taskAttention('todo')).toBe('waiting');
  expect(taskAttention('backlog')).toBe('idle');
  expect(taskAttention('done')).toBe('done');
  expect(attentionRank('needs_you')).toBeLessThan(attentionRank('working'));
  expect(attentionRank('idle')).toBeGreaterThan(attentionRank('waiting'));
});

test('a terminal belongs to the project whose folder it is in, and to none otherwise', () => {
  const inside = session('in', 'running', { projectId: undefined, workingDirectory: '/work/shop/api' });
  const lookalike = session('out', 'running', { projectId: undefined, workingDirectory: '/work/shopping' });

  expect(agentRows([inside, lookalike], [], projects, repositories, [], now).map((r) => r.key)).toEqual(['in']);
});

test('old finished work leaves the list and only a change is news', () => {
  const old = session('old', 'completed', { lastActivityAt: '2025-12-01T00:00:00Z' });
  const fresh = session('new', 'completed', { lastActivityAt: '2026-01-02T11:59:00Z' });
  const rows = agentRows([old, fresh], [], projects, repositories, [], now);

  expect(rows.map((r) => r.key)).toEqual(['new']);
  expect(agentNews(new Map([['new', 'working']]), rows)).toHaveLength(1);
  expect(agentNews(new Map([['new', 'done']]), rows)).toHaveLength(0);
  expect(agentNews(new Map(), rows)).toHaveLength(0);
});

const run = (id: string, status: string, extra: object = {}): AgentRun =>
  ({ id, status, projectId: 'p', agentId: 'orc', summary: `Goal ${id}`, startedAt: '2026-01-02T10:00:00Z', events: [], ...extra }) as unknown as AgentRun;
const orchestrator = [{ id: 'orc', name: 'Orchestrator workers' }] as Agent[];

test('workers the Orchestrator launched are agents at work while their run moves or waits for an approval', () => {
  const rows = agentRows(
    [],
    [],
    projects,
    repositories,
    [],
    now,
    { runs: [run('a', 'running'), run('b', 'awaiting_approval'), run('c', 'succeeded'), run('d', 'queued'), run('e', 'failed')], agents: orchestrator },
  );
  expect(rows.map((r) => [r.key, r.state, r.name])).toEqual([
    ['run:a', 'working', 'Orchestrator workers'],
    ['run:b', 'needs_you', 'Orchestrator workers'],
  ]);
  expect(rows[1]?.detail).toBe('Approval: Goal b');
});

test('a run that a board card already lists is not shown twice, and a run outside the projects is not listed', () => {
  const card = { id: 't', key: 'SHOP-1', title: 'Fix', projectId: 'p', status: 'in_progress', linkedRunIds: ['a'], updatedAt: '2026-01-02T11:00:00Z' } as Task;
  const rows = agentRows([], [card], projects, repositories, [], now, {
    runs: [run('a', 'running'), run('x', 'running', { projectId: 'other' }), run('y', 'running', { projectId: undefined })],
    agents: orchestrator,
  });
  expect(rows.map((r) => r.key)).toEqual(['t']);
});

test('an agent that waits for its owner is not announced as finished', () => {
  const row = (state: string) => agentRows([session('a', state)], [], projects, repositories, [], now);
  const working = new Map(row('running').map((r) => [r.key, r.state] as const));
  expect(newsText(agentNews(working, row('awaiting_input')))).toBe('Needs your answer is waiting for you');
  expect(newsText(agentNews(working, row('running')))).toBeNull();
});
