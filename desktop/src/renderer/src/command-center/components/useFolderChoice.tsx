import { useRef, useState, type ReactElement } from 'react';
import { FolderPicker } from './FolderPicker';
import { SideSheet } from './UiStates';

/** Asks for a folder of this computer. `pick` answers with its path, or null when the person closes the sheet. */
export function useFolderChoice(): { pick: () => Promise<string | null>; sheet: ReactElement } {
  const [open, setOpen] = useState(false);
  const answer = useRef<((path: string | null) => void) | null>(null);
  const settle = (path: string | null): void => {
    setOpen(false);
    answer.current?.(path);
    answer.current = null;
  };
  const pick = (): Promise<string | null> =>
    new Promise((resolve) => {
      answer.current?.(null);
      answer.current = resolve;
      setOpen(true);
    });
  return {
    pick,
    sheet: (
      <SideSheet open={open} title="Folder of the project" subtitle="Its agents work in this folder." onClose={() => settle(null)}>
        {open && <FolderPicker value="" startOpen onChange={settle} />}
      </SideSheet>
    ),
  };
}
