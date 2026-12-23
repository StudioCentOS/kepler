import { describe, expect, it } from 'vitest';
import { runActivityLine, runActivityLines, type RunStreamEvent } from './runActivity';

const TASK = '4f21c8a0-1111-4a55-9c3e-333333333333';

describe('runActivityLine', () => {
  it('says what the check found, with the command and the exit code', () => {
    const line = runActivityLine({
      id: 7,
      kind: 'evidence',
      agent: 'worker-a',
      payload: { task_id: TASK, passed: true, commit_sha: 'abc1234def', commands: ['pnpm test'], exit_codes: [0] },
    });
    expect(line).toEqual({
      key: '7',
      tone: 'ok',
      title: 'Evidence passed',
      detail: 'pnpm test · exit 0 · commit abc1234d',
    });
  });

  it('names the reviewer and its notes when the review rejects the change', () => {
    const line = runActivityLine({
      id: '9',
      kind: 'review',
      payload: { task_id: TASK, reviewer: 'codex', passed: false, verdict: 'fail', notes: ['the test was not run', 'no lockfile change'] },
    });
    expect(line?.tone).toBe('fail');
    expect(line?.title).toBe('Review rejected by codex');
    expect(line?.detail).toBe('the test was not run · no lockfile change');
  });

  it('reads the engine events it understands and drops the ones that repeat', () => {
    const started = runActivityLine({
      id: 3,
      kind: 'swarm_event',
      agent: 'worker-a',
      payload: { type: 'task_started', task_id: TASK, attempt: 1 },
    });
    expect(started?.title).toBe('Worker started');
    expect(started?.detail).toBe('4f21c8a0 · worker-a');

    // A second attempt of the same worker is a retry, not a second worker.
    const retried = runActivityLine({
      id: 5,
      kind: 'swarm_event',
      agent: 'worker-a',
      payload: { type: 'task_started', task_id: TASK, attempt: 2 },
    });
    expect(retried?.title).toBe('Worker retried');
    expect(retried?.detail).toBe('4f21c8a0 · worker-a · attempt 2');

    for (const type of ['wave_started', 'finished', 'task_finished']) {
      expect(runActivityLine({ id: 4, kind: 'swarm_event', payload: { type } })).toBeNull();
    }
    expect(runActivityLine({ id: 5, kind: 'something_new', payload: {} })).toBeNull();
  });

  it('announces a model downgrade with both models and the reason', () => {
    const line = runActivityLine({
      id: 6,
      kind: 'swarm_event',
      payload: {
        type: 'model_downgraded',
        task_id: TASK,
        attempt: 2,
        from: 'first',
        to: 'second',
        reason: 'silence',
      },
    });
    expect(line).toEqual({
      key: '6',
      tone: 'info',
      title: 'Model downgraded',
      detail: '4f21c8a0 · first -> second · silence',
    });
    const noStartingModel = runActivityLine({
      id: 7,
      kind: 'swarm_event',
      payload: { type: 'model_downgraded', task_id: 'review-greet', to: 'second', reason: 'silence' },
    });
    expect(noStartingModel?.detail).toBe('review-greet · default -> second · silence');
  });

  it('closes the run with its cost', () => {
    const line = runActivityLine({
      id: 12,
      kind: 'run_finished',
      payload: { status: 'done', conflicts: [], cost_usd: 0.125 },
    });
    expect(line).toEqual({ key: '12', tone: 'ok', title: 'Run finished', detail: '$0.1250' });
  });

  it('survives a row without an id, a payload or a known kind', () => {
    expect(runActivityLine({ kind: 'task_dispatched', payload: { status: 'failed', changed_files: ['a.ts'], models: ['openvidia/x/y'] } })).toEqual({
      key: 'task_dispatched',
      tone: 'fail',
      title: 'Worker failed',
      detail: 'a.ts · y',
    });
    expect(runActivityLine({})).toBeNull();
    expect(runActivityLine({ kind: 'evidence', payload: 'not an object' })?.tone).toBe('fail');
  });

  it('prints one line per fact when a reconnect replays the stream', () => {
    const events: RunStreamEvent[] = [
      { id: 1, kind: 'swarm_event', payload: { type: 'task_started', task_id: TASK } },
      { id: 1, kind: 'swarm_event', payload: { type: 'task_started', task_id: TASK } },
      { id: 2, kind: 'evidence', payload: { passed: false, commands: ['pnpm test'], exit_codes: [1] } },
    ];
    const lines = runActivityLines(events);
    expect(lines.map((line) => line.title)).toEqual(['Worker started', 'Evidence failed']);
  });

  it('says where the work of a run was saved, or why it was not', () => {
    expect(runActivityLine({ id: 8, kind: 'work_saved', payload: { saved: true, safe: true, branch: 'dev' } })).toMatchObject({
      tone: 'ok',
      title: 'Saved on dev and pushed',
    });
    expect(runActivityLine({ id: 81, kind: 'work_saved', payload: { saved: true, safe: true, partial: true, branch: 'dev' } })?.title).toBe('The orders that passed are saved on dev and pushed');
    expect(runActivityLine({ id: 9, kind: 'work_saved', payload: { saved: true, safe: false, branch: 'dev', reason: 'No remote.' } })).toMatchObject({
      tone: 'fail',
      title: 'Not safe, only on this machine: saved on dev, not pushed',
      detail: 'No remote.',
    });
  });

  it('never shows work as passed when nothing proves it', () => {
    const lines = [
      runActivityLine({ id: 11, kind: 'evidence', payload: { passed: true, unproven: 'the change has no test' } }),
      runActivityLine({ id: 12, kind: 'task_dispatched', payload: { status: 'done', unproven: true } }),
      runActivityLine({ id: 13, kind: 'run_finished', payload: { status: 'done', unproven: 1 } }),
    ];
    expect(lines.map((line) => line?.tone)).toEqual(['info', 'info', 'info']);
    expect(lines.map((line) => line?.title)).toEqual(['Not proven', 'Worker finished, not proven', 'Run finished, not proven']);
    expect(lines[0]?.detail).toContain('no test');
  });

  it('says in which folder work that was not accepted is kept', () => {
    expect(runActivityLine({ id: 14, kind: 'work_kept', payload: { accepted: false, folders: ['/copies/task-a'] } })).toMatchObject({
      tone: 'fail',
      title: 'Work not accepted, only on this machine',
      detail: '/copies/task-a',
    });
    expect(runActivityLine({ id: 15, kind: 'work_kept', payload: { accepted: false, cut_off: true, folders: [] } })?.title).toBe('Cut off by a restart, only on this machine');
  });
});
