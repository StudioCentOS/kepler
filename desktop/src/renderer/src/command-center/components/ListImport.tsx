import { useMemo, useState, type ReactElement } from 'react';
import type { Task } from '../../../../shared/commandCenter';
import { taskStatusLabel } from '../agentStatus';
import { api } from '../apiClient';
import { alreadyThere, bringIn, readChecklist, type ListedCard } from '../checklist';
import { SideSheet } from './UiStates';

interface ListImportProps {
  project: { id: string; name: string };
  tasks: Task[];
  onClose: () => void;
  onDone: (message: string) => void;
}

/** Turns the boxes of a Markdown file into cards, after showing which ones are new. */
export function ListImport({ project, tasks, onClose, onDone }: ListImportProps): ReactElement {
  const [list, setList] = useState<ListedCard[]>([]);
  const [made, setMade] = useState<number | null>(null);
  const [error, setError] = useState('');
  const there = useMemo(() => alreadyThere(list, tasks, project.id), [list, tasks, project.id]);
  const missing = there.filter((id) => !id).length;

  async function read(file: File | undefined): Promise<void> {
    if (!file) return;
    setError('');
    const cards = file.size > 2_000_000 ? [] : readChecklist(await file.text());
    setList(cards);
    if (cards.length === 0) setError('No boxes in this file. Kepler reads lines such as "- [ ] Write the page".');
  }

  async function add(): Promise<void> {
    setMade(0);
    setError('');
    try {
      // Asked again now: somebody may have added cards while this was open.
      const now = alreadyThere(list, (await api.getTasks()).tasks, project.id);
      const count = await bringIn(
        list,
        now,
        async (card, parentId) => (await api.createTask({ projectId: project.id, title: card.title, description: card.description, status: card.status, priority: 'medium', parentId })).task.id,
        setMade,
      );
      onDone(`${count} ${count === 1 ? 'card' : 'cards'} added to ${project.name}.`);
    } catch (cause) {
      setError(`${cause instanceof Error ? cause.message : 'It stopped.'} What was added stays: add again to go on from there.`);
    } finally {
      setMade(null);
    }
  }

  return (
    <SideSheet open title="Bring in a list" subtitle={`The boxes of a Markdown file become cards of ${project.name}. The file is not changed.`} onClose={onClose}>
      <div className="kp-list-in">
        <label>
          Markdown file
          <input type="file" accept=".md,.markdown,text/markdown" disabled={made !== null} onChange={(event) => void read(event.target.files?.[0])} />
        </label>
        {list.length > 0 && (
          <>
            <p role="status">
              {made !== null ? `Adding ${made} of ${missing}…` : missing === 0 ? 'Every card is on the board already.' : `${missing} new, ${list.length - missing} on the board already: those stay as they are.`}
            </p>
            <button type="button" className="cc-btn cc-btn-primary" disabled={made !== null || missing === 0} onClick={() => void add()}>
              Add {missing} {missing === 1 ? 'card' : 'cards'}
            </button>
            <ul>
              {list.map((card, index) => (
                <li key={index} data-under={card.parent !== undefined || undefined}>
                  <span>{card.title}</span>
                  <small>{there[index] ? 'on the board' : taskStatusLabel(card.status)}</small>
                </li>
              ))}
            </ul>
          </>
        )}
        {error && <p role="alert">{error}</p>}
      </div>
    </SideSheet>
  );
}
