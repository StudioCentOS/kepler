import { describe, expect, it } from 'vitest';
import { teamBlocker } from './teamDialogRules';

describe('team dialog blocker', () => {
  it('asks for a name first, then for a worker', () => {
    expect(teamBlocker({ loaded: true, hasProject: false, name: '', workerCount: 0 })).toBe('Name the project to continue.');
    expect(teamBlocker({ loaded: true, hasProject: false, name: 'A', workerCount: 3 })).toBe('Name the project to continue.');
    expect(teamBlocker({ loaded: true, hasProject: false, name: 'Alpha', workerCount: 0 })).toBe('Tick at least one worker to continue.');
  });

  it('does not ask for a name when editing an existing project', () => {
    expect(teamBlocker({ loaded: true, hasProject: true, name: '', workerCount: 0 })).toBe('Tick at least one worker to continue.');
  });

  it('asks for no worker when Kepler chooses, but still for a name', () => {
    expect(teamBlocker({ loaded: true, hasProject: false, name: 'Alpha', workerCount: 0, byKepler: true })).toBeNull();
    expect(teamBlocker({ loaded: true, hasProject: false, name: '', workerCount: 0, byKepler: true })).toBe('Name the project to continue.');
  });

  it('says nothing while the agents load or when the team is ready', () => {
    expect(teamBlocker({ loaded: false, hasProject: false, name: '', workerCount: 0 })).toBeNull();
    expect(teamBlocker({ loaded: true, hasProject: false, name: 'Alpha', workerCount: 1 })).toBeNull();
  });
});
