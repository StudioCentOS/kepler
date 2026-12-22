import { describe, expect, it } from 'vitest';
import type { RunStreamEvent } from './runActivity';
import { engineName, runStory, shortTime } from './runJobs';

const at = (minute: number): string => `2026-12-22T10:${String(minute).padStart(2, '0')}:00Z`;
const started = (task_id: string, attempt: number, minute: number): RunStreamEvent => ({
  id: `${task_id}-${attempt}`, kind: 'swarm_event', created_at: at(minute), payload: { type: 'task_started', task_id, attempt },
});

describe('a run told as jobs', () => {
  const orders = [{ files: ['src/greet.rs'], taskId: 'id-1' }, { files: ['docs/notes.md'], taskId: 'id-2' }];

  it('joins the engine name and the id of a task, and folds its attempts', () => {
    const { jobs, place } = runStory(
      [
        started('greet', 1, 0),
        started('greet', 2, 5),
        started('notes', 1, 0),
        { id: 4, kind: 'evidence', created_at: at(9), payload: { task_id: 'id-1', passed: true, commands: ['cargo test'] } },
        { id: 5, kind: 'swarm_event', created_at: at(10), payload: { type: 'model_downgraded', task_id: 'review-greet-2', to: 'b' } },
        { id: 6, kind: 'review', created_at: at(11), payload: { task_id: 'id-1', passed: true } },
        { id: 7, kind: 'work_saved', created_at: at(12), payload: { saved: true, safe: true, branch: 'dev' } },
      ],
      orders,
    );
    expect(jobs.map((job) => [job.attempts, job.steps.length])).toEqual([[2, 5], [1, 1]]);
    expect(shortTime(jobs[0]!.ms)).toBe('11m');
    expect(place?.title).toBe('Saved on dev and pushed');
  });

  it('gives an event it cannot place to the only job, and to none when there are more', () => {
    const lost = [started('other', 1, 0)];
    expect(runStory(lost, orders.slice(0, 1)).jobs[0]!.steps).toHaveLength(1);
    expect(runStory(lost, orders).jobs.every((job) => job.steps.length === 0)).toBe(true);
  });

  it('names a task like the engine does', () => {
    expect([engineName(['a/b/greet.test.ts']), engineName([])]).toEqual(['greet', 'order']);
    expect([shortTime(45_000), shortTime(3_900_000)]).toEqual(['45s', '1h 5m']);
  });
});
