// Which primary destination is lit in the left navigation. Exactly one may be.
export interface LeftNavState {
  activeView: string;
  centerMode: string;
  orchestratorOpen: boolean;
  /** The Inbox is drawn by the Automations view, in a tab of its own. */
  inboxOpen?: boolean;
}

// Center modes that own the screen on their own, whatever view the app last visited.
const OWNING_CENTER_MODES = new Set(['board', 'automations', 'workflows']);

// Views that replace the whole workspace: while one is open, no center mode may light another destination.
const STANDALONE_VIEWS = new Set(['brain', 'browser', 'cloud', 'settings', 'tasks']);

export function isLeftNavActive(id: string, { activeView, centerMode, orchestratorOpen, inboxOpen = false }: LeftNavState): boolean {
  if (STANDALONE_VIEWS.has(activeView)) return id === activeView;
  if (id === 'brain') return activeView === 'brain';
  if (id === 'orchestrator') {
    return centerMode !== 'board' && (activeView === 'mission_control' || centerMode === 'agent_thread');
  }
  if (id === 'agents') return activeView === 'agents' || centerMode === 'agents' || orchestratorOpen;
  if (id === 'board') return centerMode === 'board';
  if (id === 'automations' || id === 'inbox') {
    const shown = centerMode === 'automations' || centerMode === 'workflows' || activeView === 'automations';
    return shown && (id === 'inbox') === (inboxOpen && centerMode !== 'workflows');
  }
  if (id === 'plugins') {
    // Opening the board or automations from the Market leaves the view on `plugins`; the Market is then not lit.
    return !orchestratorOpen && !OWNING_CENTER_MODES.has(centerMode) && (centerMode === 'plugins' || activeView === 'plugins');
  }
  if (id === 'settings') return activeView === 'settings';
  return activeView === id;
}
