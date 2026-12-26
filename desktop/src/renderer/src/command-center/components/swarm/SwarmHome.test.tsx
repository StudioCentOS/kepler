import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { AgentRun } from '../../../../../shared/commandCenter';
import { pause, spanLabel } from './SwarmGraph';
import { firstRun, SwarmHome } from './SwarmHome';

vi.mock('../AgentFace', () => ({ AgentFace: ({ name }: { name: string }) => <i aria-label={name} /> }));

const run = (id: string, status: string, startedAt: string): AgentRun => ({ id, status, startedAt, summary: `Work ${id}`, events: [], projectId: 'p' }) as unknown as AgentRun;
const render = (runs: AgentRun[]): string => renderToStaticMarkup(<SwarmHome rows={[]} runs={runs} projects={[]} onOpenAgents={() => undefined} onOpenBoard={() => undefined} />);

describe('SwarmHome', () => {
  it('opens on the work that is moving, else on the last one', () => {
    const old = run('a', 'running', '2026-01-01T00:00:00Z');
    const last = run('b', 'failed', '2026-01-02T00:00:00Z');
    expect(firstRun([old, last])?.id).toBe('a');
    expect(firstRun([{ ...old, status: 'succeeded' }, last])?.id).toBe('b');
  });

  it('has the five tabs, and nobody at work when nothing ever ran', () => {
    const html = render([run('a', 'running', '2026-01-01T00:00:00Z')]);
    expect(html.match(/role="tab"/g)).toHaveLength(5);
    expect(html).toContain('Live');
    expect(html).toContain('Stop the workers');
    expect(render([run('a', 'failed', '2026-01-01T00:00:00Z')])).not.toContain('Stop the workers');
    expect(render([])).toContain('Nobody is working.');
  });

  it('plays a long wait short, and keeps an even pace when asked', () => {
    const events = [{ created_at: '2026-01-01T00:00:00Z' }, { created_at: '2026-01-01T00:10:00Z' }];
    expect(pause(events, 1, false, 2)).toBe(350);
    expect(pause(events, 1, true, 1)).toBe(3000);
    expect(spanLabel(events[0].created_at, '2026-01-01T00:03:40Z')).toBe('3m 40s');
  });
});
