// The terminal each project has open on the server. The page only looks at it: choosing another project or
// hiding the panel leaves the program running, and coming back finds it with what it printed meanwhile.
const KEY = 'kepler:project-terminals:v1';

function read(): Record<string, string> {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem(KEY) ?? '{}');
    return kept && typeof kept === 'object' && !Array.isArray(kept) ? (kept as Record<string, string>) : {};
  } catch {
    return {};
  }
}

function write(terminals: Record<string, string>): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(terminals));
  } catch {
    // Without storage a reload opens a new terminal.
  }
}

const slot = (projectId?: string): string => projectId || 'no-project';

export function projectTerminal(projectId?: string): string | undefined {
  const id = read()[slot(projectId)];
  return typeof id === 'string' ? id : undefined;
}

export function rememberTerminal(projectId: string | undefined, sessionId: string): void {
  write({ ...read(), [slot(projectId)]: sessionId });
}

/** Forgets a terminal that ended, unless the project already has a newer one. */
export function forgetTerminal(projectId: string | undefined, sessionId: string): void {
  const kept = read();
  if (kept[slot(projectId)] !== sessionId) return;
  delete kept[slot(projectId)];
  write(kept);
}
