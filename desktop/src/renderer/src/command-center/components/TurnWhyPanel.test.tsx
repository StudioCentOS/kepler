// @vitest-environment jsdom
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { TurnWhyPanel } from './TurnWhyPanel';

const parts = [{ name: 'Agent instructions', chars: 1200 }];

describe('why an answer came out as it did', () => {
  it('names the shared notes and only counts the private ones', () => {
    const out = renderToStaticMarkup(
      <TurnWhyPanel
        model="test-model"
        context={{
          parts,
          historyTurns: 1,
          notes: [{ scope: 'owner', kind: 'rule' }, { scope: 'project', kind: 'best_practice', title: 'Small commits' }],
        }}
      />,
    );
    expect(out).toContain('test-model, 1 earlier message<');
    expect(out).toContain('Small commits');
    expect(out).toContain('project, best practice');
    expect(out).toContain('1 note from the owner');
    expect(out).toContain('1,200 characters');
  });

  it('says so when no note applied', () => {
    const out = renderToStaticMarkup(<TurnWhyPanel context={{ parts, historyTurns: 0, notes: [] }} />);
    expect(out).toContain('No approved note or lesson applied');
    expect(out).toContain('no earlier messages');
  });
});
