import { describe, expect, it } from 'vitest';
import { taskBranch, taskOutcome, type LaunchedTask } from './AntigravityThreadView';

const summary = (files: string, tail = '') =>
  `succeeded; exit_code=Some(0); branch=Some("work/ab12/task-order"); files=${files}; models=[""]; cost_usd=None; reviewer=report; verdict=ok; evidence_passed=true; cost_usd=None${tail}`;
const task = (status: string, text: string): LaunchedTask => ({ taskId: 't', title: 'x', status, summary: text });

describe('the result of a finished task', () => {
  it('has no branch to merge when a report changed no file', () => {
    expect(taskBranch(task('done', summary('[]')))).toBeUndefined();
    expect(taskBranch(task('done', summary('["src/a.rs"]')))).toBe('work/ab12/task-order');
  });

  it('shows the answer of a report and nothing for a branch of changes', () => {
    expect(taskOutcome(task('done', summary('[]', '; report: 42 Rust files\n- core: 30')))).toBe('42 Rust files\n- core: 30');
    expect(taskOutcome(task('done', summary('["src/a.rs"]')))).toBe('');
    expect(taskOutcome(task('running', summary('[]', '; report: early')))).toBe('');
  });
});
