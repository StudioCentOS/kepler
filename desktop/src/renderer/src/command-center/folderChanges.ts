import { diffStats } from './components/ResultActions';

/** What is not committed in the folder of a project: files with counted lines, and new files git does not know. */
export interface FolderChanges {
  files: number;
  added: number;
  removed: number;
  fresh: number;
}

/** `null` when there is nothing to show: a bar that says "+0 -0" says nothing. */
export function folderChanges(status: string, diff: string): FolderChanges | null {
  const { files, added, removed } = diffStats(diff);
  const fresh = status.split('\n').filter((line) => line.trim().startsWith('??')).length;
  if (added + removed === 0 && fresh === 0) return null;
  return { files: added + removed > 0 ? files : 0, added, removed, fresh };
}

export function changedWords({ files, fresh }: FolderChanges): string {
  const count = (many: number, word: string): string => `${many} ${word}${many === 1 ? '' : 's'}`;
  return [files > 0 ? `${count(files, 'file')} not committed` : '', fresh > 0 ? count(fresh, 'new file') : ''].filter(Boolean).join(', ');
}
