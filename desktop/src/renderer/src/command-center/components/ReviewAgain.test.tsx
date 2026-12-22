import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import { PlanDecisionCard } from './PlanDecisionCard';

const review = vi.hoisted(() => ({ answered: false }));
vi.mock('../useRunEvents', () => ({
  useRunEvents: () => [
    { id: 2, kind: 'work_kept', payload: { folders: ['/w/task-a'], accepted: false }, created_at: '2026-01-01T00:00:01Z' },
    { id: 1, kind: 'review', payload: { task_id: 't', passed: false, answered: review.answered, delivery: { branch: 'b' } }, created_at: '2026-01-01T00:00:00Z' },
  ],
}));

const card = (status = 'failed'): string => {
  const order = '---\nmodel: auto\nfiles:\n- a.py\nverify: true\n---\nGOAL: Change a word.\n1. Change it.\n';
  return renderToStaticMarkup(<PlanDecisionCard orders={[order]} verticals={[]} progress={[{ taskId: 't', status, outcome: '' }]} runId="r" action={null} />);
};

it('offers the review again in sight, outside the folded row, and does not call the work failed', () => {
  review.answered = false;
  const out = card();
  expect(out).toContain('>No verdict<');
  expect(out.indexOf('Review again')).toBeGreaterThan(out.lastIndexOf('</details>'));
});

it('does not ask twice a reviewer that said no', () => {
  review.answered = true;
  const out = card();
  expect(out).toContain('>Failed<');
  expect(out).not.toContain('Review again');
});

it('does not say that the work was not accepted while a reviewer reads it again', () => {
  review.answered = false;
  expect(card()).toContain('Work not accepted');
  expect(card('running')).not.toContain('Work not accepted');
});
