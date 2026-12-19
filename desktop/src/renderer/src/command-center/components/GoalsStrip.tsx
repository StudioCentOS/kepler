// The goals of the project, above its board: each one with the share of its cards that are done.
// Choosing a goal narrows the board to its cards, and a card typed in meanwhile joins it.
import { Plus, Trash2 } from 'lucide-react';
import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import type { Goal, GoalStatus, Task } from '../../../../shared/commandCenter';
import { goalProgress, orderGoals } from '../hyperBoard';

export type GoalPatch = Partial<Pick<Goal, 'title' | 'description' | 'status' | 'dueDate'>>;

const STATUSES: ReadonlyArray<{ id: GoalStatus; label: string }> = [
  { id: 'open', label: 'Open' },
  { id: 'done', label: 'Done' },
  { id: 'dropped', label: 'Dropped' },
];

export function deleteGoalPrompt(title: string): string {
  return `Delete the goal "${title}"? Its cards stay on the board, without a goal.`;
}

interface Props {
  goals: readonly Goal[];
  tasks: readonly Task[];
  /** The goal the board is narrowed to, or '' for all of them. */
  selectedId: string;
  onSelect: (goalId: string) => void;
  onCreate: (title: string) => Promise<void>;
  onUpdate: (goalId: string, patch: GoalPatch) => Promise<void>;
  onDelete: (goalId: string) => Promise<void>;
  onError: (message: string) => void;
}

export function GoalsStrip({ goals, tasks, selectedId, onSelect, onCreate, onUpdate, onDelete, onError }: Props): ReactElement {
  const [adding, setAdding] = useState(false);
  const [title, setTitle] = useState('');
  const ordered = orderGoals(goals);
  const selected = goals.find((goal) => goal.id === selectedId);
  const [name, setName] = useState(selected?.title ?? '');
  useEffect(() => setName(selected?.title ?? ''), [selected?.id, selected?.title]);

  const run = (work: Promise<void>): void => void work.catch((e: unknown) => onError(e instanceof Error ? e.message : 'The change was not saved.'));
  const add = (event: FormEvent): void => {
    event.preventDefault();
    const next = title.trim();
    if (next.length < 2) return;
    setTitle('');
    setAdding(false);
    run(onCreate(next));
  };

  return (
    <section className="kp-goals" aria-label="Goals">
      <div className="kp-goals-row">
        <h3>Goals</h3>
        <ul>
          {ordered.map((goal) => {
            const { total, done, percent } = goalProgress(goal.id, tasks);
            return (
              <li key={goal.id}>
                <button
                  type="button"
                  className={`kp-goal is-${goal.status}`}
                  aria-pressed={goal.id === selectedId}
                  title={total ? `${done} of ${total} cards done` : 'No card yet'}
                  onClick={() => onSelect(goal.id === selectedId ? '' : goal.id)}
                >
                  <span className="kp-goal-title">{goal.title}</span>
                  <span className="kp-goal-count">{total ? `${done}/${total}` : 'No cards'}</span>
                  <span className="kp-goal-bar" role="progressbar" aria-label={`${goal.title} progress`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent}>
                    <i style={{ width: `${percent}%` }} />
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
        {adding ? (
          <form className="kp-goals-add" onSubmit={add}>
            <input
              className="cc-input"
              aria-label="Goal title"
              placeholder="What should this project reach?"
              value={title}
              autoFocus
              onChange={(e) => setTitle(e.target.value)}
              onKeyDown={(e) => e.key === 'Escape' && setAdding(false)}
            />
            <button type="submit" className="kp-hb-btn is-primary" disabled={title.trim().length < 2}>Add</button>
          </form>
        ) : (
          <button type="button" className="kp-hb-btn" onClick={() => setAdding(true)}>
            <Plus size={14} aria-hidden="true" /> {goals.length ? 'Goal' : 'Add a goal'}
          </button>
        )}
      </div>

      {selected && (
        <div className="kp-goal-edit">
          <input
            className="cc-input"
            aria-label="Goal name"
            value={name}
            onChange={(e) => setName(e.target.value)}
            onBlur={() => name.trim().length >= 2 && name.trim() !== selected.title && run(onUpdate(selected.id, { title: name.trim() }))}
            onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
          />
          <select className="cc-input" aria-label="Goal status" value={selected.status} onChange={(e) => run(onUpdate(selected.id, { status: e.target.value as GoalStatus }))}>
            {STATUSES.map((status) => (
              <option key={status.id} value={status.id}>{status.label}</option>
            ))}
          </select>
          <input
            className="cc-input"
            type="date"
            aria-label="Goal due date"
            value={selected.dueDate ?? ''}
            onChange={(e) => run(onUpdate(selected.id, { dueDate: e.target.value }))}
          />
          <button
            type="button"
            className="kp-hb-btn"
            aria-label={`Delete goal ${selected.title}`}
            onClick={() => {
              if (window.confirm(deleteGoalPrompt(selected.title))) {
                onSelect('');
                run(onDelete(selected.id));
              }
            }}
          >
            <Trash2 size={14} aria-hidden="true" />
          </button>
        </div>
      )}
    </section>
  );
}
