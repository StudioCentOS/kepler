import { useEffect, useState } from 'react';
import { api } from './apiClient';

/** The names of the machines the terminals are joined to; empty while they are read, or when none is. */
export function useMachines(): string[] {
  const [names, setNames] = useState<string[]>([]);
  useEffect(() => {
    let here = true;
    api.terminalMachines().then((told) => { if (here) setNames((told.machines ?? []).map((machine) => machine.name)); }, () => undefined);
    return () => { here = false; };
  }, []);
  return names;
}
