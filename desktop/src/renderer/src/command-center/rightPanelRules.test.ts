import { describe, expect, it } from 'vitest';
import { showsWorkflowProperties } from './rightPanelRules';

describe('right panel body', () => {
  it('falls back to the review inspector until the workflow dock exists', () => {
    // Opening Automations first used to hide the inspector in favour of a dock that was never mounted: a blank panel.
    expect(showsWorkflowProperties({ workflowsOpened: false, centerMode: 'automations', panelView: 'review' })).toBe(false);
  });

  it('gives the panel to the workflow dock once Workflows was opened', () => {
    expect(showsWorkflowProperties({ workflowsOpened: true, centerMode: 'automations', panelView: 'review' })).toBe(true);
    expect(showsWorkflowProperties({ workflowsOpened: true, centerMode: 'workflows', panelView: 'review' })).toBe(true);
  });

  it('never takes over another panel or another page', () => {
    expect(showsWorkflowProperties({ workflowsOpened: true, centerMode: 'board', panelView: 'review' })).toBe(false);
    expect(showsWorkflowProperties({ workflowsOpened: true, centerMode: 'automations', panelView: 'home' })).toBe(false);
  });
});
