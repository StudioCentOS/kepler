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
    expect(out).toContain('kp-decision-report-body');
    expect(out).toContain('<details class="kp-job" open="">');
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
    const broken = 'succeeded; review notes: failed: a read-only task changed files: a.rs; exit_code=Some(0); models=["m"]';
    expect(taskOutcome({ taskId: 't', title: 'x', status: 'failed', summary: broken })).toBe('a read-only task changed files: a.rs');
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

describe('a job in the chat', () => {
  it('is one closed line, and keeps the check inside', () => {
    const order = '---\nmodel: auto\nfiles:\n- a.txt\nverify: sha256sum -c list\n---\nGOAL: Change a word.\n1. Change it.\n';
    const out = renderToStaticMarkup(
      <PlanDecisionCard orders={[order]} verticals={[]} progress={[{ status: 'failed', outcome: 'no such file\nlong output' }]} attempt={{ number: 1, of: 2 }} action={null} />,
    );
    const line = out.slice(out.indexOf('<summary>'), out.indexOf('</summary>'));
    expect(out).toContain('<details class="kp-job"><summary>');
    expect(line).toContain('try 1 of 2');
    expect(line).toContain('no such file');
    expect(line).not.toContain('long output');
    expect(line).not.toContain('sha256sum');
    expect(out).toContain('<code>sha256sum -c list</code>');
    expect(out).toContain('data-replaced="true"');
  });
});

describe('an order whose state is not known yet', () => {
  it('shows no state at all', () => {
    const order = '---\nmodel: auto\nverify: true\n---\nGOAL: Change a word.\n1. Change it.\n';
    const card = (status: string): string =>
      renderToStaticMarkup(<PlanDecisionCard orders={[order]} verticals={[]} progress={[{ status, outcome: '' }]} action={null} />);
    expect(card('')).not.toContain('kp-decision-status');
    expect(card('running')).toContain('Working');
  });
});
