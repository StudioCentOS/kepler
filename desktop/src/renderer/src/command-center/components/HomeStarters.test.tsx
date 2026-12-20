import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { AgentRow } from '../agentStatus';
import { HomeStarters, STARTERS, WorkingNow, liveRows, projectLiveText, workLabel, workingSummary } from './HomeStarters';

const row = (key: string, state: AgentRow['state'], at: string, detail = ''): AgentRow => ({
  key,
  state,
  name: `agent ${key}`,
  faceId: 'f',
  projectId: 'p',
  detail,
  at,
});

describe('what is running, on the first screen', () => {
  it('lists only what is working or waiting, the waiting ones first, then the newest', () => {
    const rows = [
      row('done', 'done', '2026-12-20T10:00:00Z'),
      row('old', 'working', '2026-12-20T09:00:00Z'),
      row('new', 'working', '2026-12-20T11:00:00Z'),
      row('ask', 'needs_you', '2026-12-20T08:00:00Z'),
      row('idle', 'idle', '2026-12-20T12:00:00Z'),
    ];
    expect(liveRows(rows).map((r) => r.key)).toEqual(['ask', 'new', 'old']);
    expect(liveRows(rows, 1).map((r) => r.key)).toEqual(['ask']);
  });

  it('says what the work is, and falls back to the agent name only when it has no description', () => {
    expect(workLabel(row('a', 'working', 't', 'Add a notes file'))).toBe('Add a notes file');
    expect(workLabel(row('b', 'working', 't', '  '))).toBe('agent b');
  });

  it('counts in plain words', () => {
    expect(workingSummary(1, 0)).toBe('1 working');
    expect(workingSummary(0, 2)).toBe('2 need you');
    expect(workingSummary(3, 1)).toBe('1 needs you · 3 working');
  });

  it('says in words what a project is doing, and nothing when it is quiet', () => {
    const mine = (key: string, state: AgentRow['state'], projectId: string): AgentRow => ({ ...row(key, state, 't'), projectId });
    const rows = [mine('a', 'working', 'p1'), mine('b', 'working', 'p1'), mine('c', 'needs_you', 'p1'), mine('d', 'done', 'p1'), mine('e', 'working', 'p2')];
    expect(projectLiveText(rows, 'p1')).toBe('1 needs you · 2 working');
    expect(projectLiveText(rows, 'p2')).toBe('1 working');
    expect(projectLiveText(rows, 'p3')).toBe('');
    expect(projectLiveText(rows, '')).toBe('');
  });

  it('renders nothing when nothing runs', () => {
    expect(renderToStaticMarkup(<WorkingNow rows={[]} working={0} waiting={0} onOpen={() => undefined} />)).toBe('');
  });

  it('flags a wait differently from plain work', () => {
    const html = renderToStaticMarkup(<WorkingNow rows={[row('a', 'needs_you', 't', 'Approve plan')]} working={1} waiting={1} onOpen={() => undefined} />);
    expect(html).toContain('is-waiting');
    expect(html).toContain('1 needs you · 1 working');
    expect(html).toContain('Approve plan');
  });
});

describe('ways to start', () => {
  it('offers four starters, each a sentence that reaches the composer', () => {
    expect(STARTERS).toHaveLength(4);
    const html = renderToStaticMarkup(<HomeStarters onPick={() => undefined} />);
    for (const starter of STARTERS) expect(html).toContain(starter.title);
    expect(new Set(STARTERS.map((s) => s.prompt)).size).toBe(4);
  });

  it('keeps read-only starters from asking for edits', () => {
    const readOnly = STARTERS.filter((s) => ['review', 'explain'].includes(s.id));
    for (const starter of readOnly) expect(starter.prompt).toMatch(/Do not change any file/);
  });
});
