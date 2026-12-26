// Why the team dialog cannot save yet, in words the person can act on. Null when it can.
export function teamBlocker(input: { loaded: boolean; hasProject: boolean; name: string; workerCount: number; byKepler?: boolean }): string | null {
  if (!input.loaded) return null;
  if (!input.hasProject && input.name.trim().length < 2) return 'Name the project to continue.';
  if (input.workerCount === 0 && !input.byKepler) return 'Tick at least one worker to continue.';
  return null;
}
