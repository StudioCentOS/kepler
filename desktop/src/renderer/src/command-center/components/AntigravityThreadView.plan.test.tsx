// @vitest-environment jsdom
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { ClientBrainArtifact } from '../apiClient';
import { ArtifactCard } from './AntigravityThreadView';

function plan(status: string, summary: string): ClientBrainArtifact {
  return {
    id: 'art-1',
    kind: 'plan',
    title: 'Plan · 1 order',
    summary,
    steps: [{ id: 'step-1', title: 'List every crate', status }],
  } as ClientBrainArtifact;
}

const draw = (artifact: ClientBrainArtifact): string =>
  renderToStaticMarkup(
    <ArtifactCard artifact={artifact} verticals={[]} onToast={() => undefined} onDispatchStepToHerdr={() => undefined} />,
  );

describe('a plan the dispatcher refused', () => {
  it('says so on the step and offers no way to launch it', () => {
    const out = draw(plan('rejected', 'Rejected: The order has no file perimeter'));
    expect(out).toContain('Failed');
    expect(out).not.toContain('Ready');
    expect(out).not.toContain('Dispatch this step to Herdr CLI');
  });

  it('keeps the launch button on a step that passed', () => {
    const out = draw(plan('approved', 'Every order respects the dispatcher rules.'));
    expect(out).toContain('Dispatch this step to Herdr CLI');
  });
});
