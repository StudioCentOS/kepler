import { useEffect, useState, type ReactElement } from 'react';
import { ArrowUp, Folder, FolderGit2 } from 'lucide-react';
import { api } from '../apiClient';

type FolderList = Awaited<ReturnType<typeof api.listFolders>>;

/** Choose a folder of this computer by looking, never by typing its path. */
export function FolderPicker({ value, onChange, startOpen = false }: { value: string; onChange: (path: string) => void; startOpen?: boolean }): ReactElement {
  const [list, setList] = useState<FolderList | null>(null);
  const [filter, setFilter] = useState('');
  const [error, setError] = useState('');

  const open = (path: string): void => {
    setError('');
    setFilter('');
    api
      .listFolders(path)
      .then(setList)
      .catch((err: unknown) => setError(err instanceof Error ? err.message : 'Could not read the folders'));
  };
  const choose = (path: string): void => {
    onChange(path);
    setList(null);
  };

  useEffect(() => {
    if (startOpen) open(value);
    // Only on arrival: afterwards the person drives it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  if (!list) {
    return (
      <div className="kp-folder-chosen">
        <button type="button" className="cc-btn" onClick={() => open(value)}>
          <Folder size={14} aria-hidden="true" /> {value ? 'Change folder' : 'Choose a folder'}
        </button>
        {value && <code title={value}>{value}</code>}
        {error && <span role="alert">{error}</span>}
      </div>
    );
  }

  const needle = filter.trim().toLowerCase();
  return (
    <div className="kp-folders" role="group" aria-label="Folders">
      <div className="kp-folders-bar">
        <button type="button" className="cc-btn cc-btn-sm" disabled={!list.parent} onClick={() => open(list.parent ?? '')} aria-label="Up one folder">
          <ArrowUp size={14} aria-hidden="true" />
        </button>
        <code title={list.path}>{list.path}</code>
        <button type="button" className="kp-ws-primary" disabled={!list.parent} title={list.parent ? undefined : 'This is your whole home folder. Open the folder of the project.'} onClick={() => choose(list.path)}>Use this folder</button>
      </div>
      <input type="search" value={filter} placeholder="Filter" aria-label="Filter folders" onChange={(event) => setFilter(event.target.value)} />
      <ul>
        {list.folders.filter((f) => f.name.toLowerCase().includes(needle)).map((folder) => (
          <li key={folder.path}>
            <button type="button" onClick={() => open(folder.path)} title={`Open ${folder.name}`}>
              {folder.git ? <FolderGit2 size={15} aria-hidden="true" /> : <Folder size={15} aria-hidden="true" />}
              <span>{folder.name}</span>
            </button>
            <button type="button" className="kp-folders-pick" onClick={() => choose(folder.path)} aria-label={`Select ${folder.name}`}>Select</button>
          </li>
        ))}
        {list.folders.length === 0 && <li><span>No folders inside</span></li>}
      </ul>
      {error && <span role="alert">{error}</span>}
    </div>
  );
}
