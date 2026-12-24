import { describe, expect, it } from 'vitest';
import type { ChatPlan } from '../../../shared/chatPlans';
import { orderFields, readOrder, rewriteOrder } from './planOrders';
import { planGroups, planState, planTitle } from './planState';
import { daysLeft } from './components/vault/VaultTrash';

const ORDER = '---\nmodel: auto\nkind: file\nvertical: v02-backend\nfiles:\n- src/a.rs\n- src/b.rs\nread:\n- docs/guide.md\nverify: cargo test -p a\n---\nGOAL: the greeting reads `hello`.\n1. Open `src/a.rs`.\n2. Change the text.\n';

const plan = (given: Partial<ChatPlan> = {}): ChatPlan => ({
  turnId: 't', projectId: 'p', conversationId: 'c', request: 'Greet people', createdAt: '2026-12-24T01:00:00Z', valid: true,
  problems: [], orders: [ORDER], runId: null, runStatus: null, tasks: [], deletedAt: null, ...given,
});
const task = (status: string): ChatPlan['tasks'][number] => ({ taskId: status, title: 'x', status, summary: '' });

describe('an order as fields', () => {
  it('comes back the same when nothing changed', () => {
    const again = rewriteOrder(ORDER, orderFields(ORDER));
    expect(readOrder(again)).toEqual({ ...readOrder(ORDER), text: again.trim() });
    expect(orderFields(again)).toEqual(orderFields(ORDER));
    expect(again).toContain('read:\n- docs/guide.md');
  });

  it('changes only what was changed', () => {
    const next = rewriteOrder(ORDER, { goal: 'the greeting\nreads good morning.', files: ['src/c.rs', ' '], verify: 'cargo test\n -p c', steps: '1. Do it.' });
    expect(orderFields(next)).toEqual({ goal: 'the greeting reads good morning.', files: ['src/c.rs'], verify: 'cargo test -p c', steps: '1. Do it.' });
    expect(next).toContain('vertical: v02-backend');
    expect(next).not.toContain('src/a.rs');
    expect(next.match(/^files:/gm)).toHaveLength(1);
  });

  it('gives a text without a head one that can be read', () => {
    expect(orderFields(rewriteOrder('do it', { ...orderFields('do it'), goal: 'it is done', files: ['a.md'] }))).toEqual({ goal: 'it is done', files: ['a.md'], verify: '', steps: 'do it' });
  });
});

describe('a plan of the chat', () => {
  it('says how it stands', () => {
    expect(planState(plan())).toBe('ready');
    expect(planState(plan({ valid: false }))).toBe('broken');
    expect(planState(plan({ runId: 'r', runStatus: 'running', tasks: [task('done'), task('running')] }))).toBe('working');
    expect(planState(plan({ runId: 'r', runStatus: 'failed', tasks: [task('done'), task('failed')] }))).toBe('failed');
    // A later review accepted every order of a run that had ended badly.
    expect(planState(plan({ runId: 'r', runStatus: 'failed', tasks: [task('done')] }))).toBe('done');
    expect(planState(plan({ runId: 'r', runStatus: 'stopped', tasks: [task('failed')] }))).toBe('stopped');
  });

  it('is named by its first order, else by the request', () => {
    expect(planTitle(plan())).toBe('The greeting reads hello');
    expect(planTitle(plan({ orders: ['nothing to read'] }))).toBe('Greet people');
    expect(planTitle(plan({ orders: [], request: '' }))).toBe('A plan without a goal');
  });

  it('is listed with what moves and what waits before the past', () => {
    const groups = planGroups([plan({ turnId: 'old', runId: 'r', runStatus: 'done', tasks: [task('done')] }), plan({ turnId: 'new' }), plan({ turnId: 'live', runId: 'r', runStatus: 'running', tasks: [task('running')] })]);
    expect(groups.map((group) => [group.title, group.plans.map((item) => item.turnId)])).toEqual([['At work', ['live']], ['Ready to start', ['new']], ['Finished', ['old']]]);
  });
});

describe('a deleted note', () => {
  it('says how long it can come back', () => {
    const now = Date.parse('2026-12-24T12:00:00Z');
    expect(daysLeft('2026-12-24T12:00:00Z', now)).toBe('30 days left');
    expect(daysLeft('2026-11-25T12:00:00Z', now)).toBe('last day');
  });
});
