import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { taskOutcome, taskUnproven } from './AntigravityThreadView';
import { PlanDecisionCard, withInlineCode } from './PlanDecisionCard';

describe('the goal of a plan', () => {
  it('shows code as code, with no backticks left over', () => {
    const out = renderToStaticMarkup(<p>{withInlineCode('`divide(a, b)` raises `ValueError` when `b` is zero.')}</p>);
    expect(out).toBe('<p><code>divide(a, b)</code> raises <code>ValueError</code> when <code>b</code> is zero.</p>');
  });

  it('leaves a sentence without code alone, and a lone backtick too', () => {
    expect(renderToStaticMarkup(<p>{withInlineCode('Plain words.')}</p>)).toBe('<p>Plain words.</p>');
    expect(renderToStaticMarkup(<p>{withInlineCode('a ` b')}</p>)).toBe('<p>a ` b</p>');
  });
});

describe('the result of a finished report', () => {
  const order = '---\nmodel: auto\nkind: report\nverify: true\n---\nGOAL: Count the Rust files per crate.\n1. Count.\n';
  const card = (status: string, outcome: string): string =>
    renderToStaticMarkup(
      <PlanDecisionCard orders={[order]} verticals={[]} progress={[{ status, outcome }]} action={null} />,
    );

  it('is read as formatted text inside a report block', () => {
    const out = card('done', '## Totals\n\n- core: 30\n- cli: 12');
    expect(out).toContain('kp-decision-report');
    expect(out).toContain('<h3>Totals</h3>');
    expect(out).toContain('<li>core: 30</li>');
    expect(out).not.toContain('## Totals');
  });

  it('keeps a failure as one plain line, not a report', () => {
    const out = card('failed', 'verification failed: no Cargo.toml');
    expect(out).toContain('kp-decision-outcome');
    expect(out).not.toContain('kp-decision-report');
  });
});

describe('a task the reviewer refused', () => {
  it('says why, and not that the worker succeeded', () => {
    const summary = 'succeeded; exit_code=Some(0); verdict=fail; review notes: calc.py:9 wrong result; not proven: no test';
    expect(taskOutcome({ taskId: 't', title: 'x', status: 'failed', summary })).toBe('calc.py:9 wrong result');
  });
});

describe('work that no check looks at', () => {
  it('is never shown as plain done', () => {
    const order = '---\nmodel: auto\nverify: true\n---\nGOAL: Change a word.\n1. Change it.\n';
    const card = (summary: string): string => {
      const task = { taskId: 't', title: 'Change a word', status: 'done', summary };
      const progress = [{ status: task.status, outcome: '', unproven: taskUnproven(task) }];
      return renderToStaticMarkup(<PlanDecisionCard orders={[order]} verticals={[]} progress={progress} action={null} />);
    };
    expect(card('succeeded; exit_code=Some(0); not proven: the change has no test')).toContain('data-status="unproven">Done, not proven<');
    expect(card('succeeded; exit_code=Some(0)')).toContain('data-status="done">Done<');
  });
});
