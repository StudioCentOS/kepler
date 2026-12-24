import { describe, expect, it } from 'vitest';
import type { RunStreamEvent } from '../../../shared/runActivity';
import { acceptedOrders, facesOf, hive, splitGoal, swarmScene, type SwarmTask } from './swarmScene';

const run = { id: 'r', goal: 'Fix the login page. It fails on a phone.', status: 'succeeded', startedAt: '2026-01-01T10:00:00Z' };
const task = (id: string, title: string, status = 'done'): SwarmTask => ({ id, title, status, acceptance_criteria: 'It works.', created_at: `2026-01-01T10:00:0${id}Z` });
let clock = 0;
const event = (kind: string, payload: object, agent = 'swarm'): RunStreamEvent => ({ id: ++clock, kind, agent, payload, created_at: new Date(Date.parse(run.startedAt) + clock * 1000).toISOString() });
const engine = (type: string, payload: object = {}): RunStreamEvent => event('swarm_event', { type, ...payload });

const tasks = [task('1', 'The form fits'), task('2', 'The button answers', 'failed')];
const story = [
  engine('wave_started', { wave: 0, tasks: ['form', 'button'] }),
  engine('task_started', { task_id: 'form', attempt: 1 }),
  engine('task_started', { task_id: 'button', attempt: 1 }),
  engine('model_downgraded', { task_id: 'button', attempt: 2, from: 'a/b/first', to: 'a/b/second', reason: 'silence' }),
  engine('task_started', { task_id: 'button', attempt: 2 }),
  engine('task_finished', { task_id: 'form', succeeded: true, detail: 'ok' }),
  engine('task_finished', { task_id: 'button', succeeded: false, detail: 'wrote outside its files' }),
  event('evidence', { task_id: '1', passed: true, commands: ['make test'], unproven: 'the change has no test' }),
  event('review', { task_id: '1', passed: true, reviewer: 'opencode/x/reader', notes: [] }),
  event('task_dispatched', { task_id: '1', status: 'done', changed_files: ['form.css'], models: ['a/b/first'], summary: 'succeeded; branch=Some("work/r/task-form")' }),
  event('task_dispatched', { task_id: '2', status: 'failed', changed_files: [], models: [], summary: 'failed: wrote outside its files; exit_code=None' }),
  event('work_saved', { safe: true, saved: true, branch: 'dev' }),
  event('run_finished', { status: 'failed' }),
];

describe('swarmScene', () => {
  it('tells who did what from the facts of a run, old runs without orders too', () => {
    const scene = swarmScene(run, tasks, story);
    expect(scene.title).toBe('Fix the login page');
    expect(scene.line).toBe('It fails on a phone.');
    expect(scene.orders.map((order) => [order.name, order.title, order.state])).toEqual([['form', 'The form fits', 'unproven'], ['button', 'The button answers', 'failed']]);
    expect(scene.orders[0].steps.map((step) => step.state)).toEqual(['ok', 'warn', 'ok']);
    expect(scene.orders[1]).toMatchObject({ attempts: 2, model: 'second', why: 'wrote outside its files' });
    expect(scene.members.map((member) => member.name)).toEqual(['orchestrator', 'form', 'button', 'checks', 'reader']);
    expect(scene.posts[0]).toMatchObject({ from: 'orchestrator', to: 'form', text: 'The form fits\n\nIt works.' });
    expect(scene.posts.find((post) => post.from === 'form')?.text).toContain('`form.css`');
    expect(scene.edges).toContainEqual({ from: 'reader', to: 'form', count: 1 });
    expect(scene.outcome).toMatchObject({ tone: 'ok', title: 'Saved on dev and pushed' });
    expect(acceptedOrders(scene)).toBe(1);
  });

  it('is the same swarm earlier when it is played back, with the same names', () => {
    const scene = swarmScene(run, tasks, story, 3);
    expect(scene.orders.map((order) => [order.name, order.state])).toEqual([['form', 'working'], ['button', 'working']]);
    expect(scene.posts).toHaveLength(2);
    expect(scene.outcome).toBeNull();
    expect(swarmScene(run, tasks, story, 0).orders.every((order) => order.state === 'waiting')).toBe(true);
  });

  it('shows the whole order when it was recorded, and says it once', () => {
    const sent = event('order_sent', { task_id: '1', name: 'form', worker: 'opencode/a/b/first', goal: 'The form fits', files: ['form.css'], steps: ['Set the width.'], check: ['No scroll.'] });
    const scene = swarmScene({ ...run, status: 'running' }, tasks.slice(0, 1), [sent, engine('wave_started', { tasks: ['form'] })]);
    expect(scene.live).toBe(true);
    expect(scene.posts).toHaveLength(1);
    expect(scene.posts[0].text).toContain('1. Set the width.');
    expect(scene.orders[0]).toMatchObject({ model: 'first', files: ['form.css'], state: 'waiting' });
  });

  it('says of an accepted order nothing of the attempts that were refused', () => {
    const one = [task('1', 'The form fits')];
    const events = [
      engine('task_started', { task_id: 'form', attempt: 1 }),
      engine('task_finished', { task_id: 'form', succeeded: true }),
      event('order_sent', { task_id: '1', name: 'form', goal: 'The form fits', worker: 'a/b' }),
      event('evidence', { task_id: '1', passed: false, commands: ['make test'] }),
      engine('task_started', { task_id: 'form', attempt: 2 }),
      engine('task_finished', { task_id: 'form', succeeded: true }),
      event('evidence', { task_id: '1', passed: true, commands: ['make test'] }),
      event('review', { task_id: '1', passed: false, reviewer: 'x/first', notes: ['Too wide'] }),
      event('review', { task_id: '1', passed: true, reviewer: 'x/second', notes: [] }),
      event('task_dispatched', { task_id: '1', status: 'done', changed_files: ['form.css'], models: [], summary: '' }),
    ];
    const at = (upTo: number) => swarmScene(run, one, events, upTo).orders[0]!;
    expect(at(4).why).toBe('The check failed');
    expect([at(5).why, at(5).steps.map((step) => step.state)]).toEqual(['', ['todo', 'todo', 'todo']]);
    expect(at(8).why).toBe('Too wide');
    expect(at(10)).toMatchObject({ state: 'done', why: '', steps: [{ state: 'ok' }, { state: 'ok' }, { state: 'ok' }] });
  });

  it('keeps an order apart from the members who have its name', () => {
    const three = [task('1', 'One'), task('2', 'Two'), task('3', 'Three')];
    const events = [
      engine('wave_started', { wave: 0, tasks: ['checks', 'orchestrator', 'reader'] }),
      engine('task_started', { task_id: 'checks', attempt: 1 }),
      event('evidence', { task_id: '1', passed: true, commands: [] }),
      event('review', { task_id: '1', passed: true, reviewer: 'x/reader', notes: [] }),
    ];
    const names = swarmScene(run, three, events).members.map((member) => member.name);
    expect(names).toEqual(['orchestrator', 'checks (order)', 'orchestrator (order)', 'reader (order)', 'checks', 'reader']);
  });

  it('does not leave a worker at work in a run that is over', () => {
    const cut = story.slice(0, 3);
    expect(swarmScene({ ...run, status: 'stopped' }, [task('1', 'a', 'in_progress'), task('2', 'b', 'in_progress')], cut).orders.map((order) => order.state)).toEqual(['stopped', 'stopped']);
  });

  it('cuts a long goal at a word and keeps the rest', () => {
    const goal = splitGoal(`${'Word '.repeat(40)}end`);
    expect(goal.title.length).toBeLessThanOrEqual(90);
    expect(`${goal.title} ${goal.line}`).toBe(`${'Word '.repeat(40)}end`);
    expect(splitGoal('From the owner: Correction: the check line is wrong. Send it again.')).toEqual({ title: 'Correction: the check line is wrong', line: 'Send it again.' });
    expect(splitGoal('').title).toBe('Work without a goal');
    expect(splitGoal('Bump to 0.8.1 now').title).toBe('Bump to 0.8.1 now');
  });
});

describe('hive', () => {
  it('never puts two cells in one place, nor on the middle one', () => {
    const cells = [{ x: 0, y: 0 }, ...hive(24)];
    for (const [index, a] of cells.entries()) for (const b of cells.slice(index + 1)) expect(Math.hypot(a.x - b.x, a.y - b.y)).toBeGreaterThan(1.7);
  });
});

describe('facesOf', () => {
  it('gives two of a kind only when every kind is taken, and always the same face to a name', () => {
    const kind = (id: string): string => String(id.length % 3);
    const faces = facesOf(['abc', 'def', 'ghi', 'jkl'], kind);
    expect(faces.get('abc')).toBe('abc');
    expect([...faces.values()].slice(0, 2).map(kind)).toHaveLength(new Set([...faces.values()].slice(0, 2).map(kind)).size);
    expect(facesOf(['abc', 'def', 'ghi', 'jkl'], kind)).toEqual(faces);
  });
});
