// What the reviews of a project taught: what the agents read already, and what waits for a person.
import { useCallback, useEffect, useState, type ReactElement } from 'react';
import type { Lesson } from '../../../../../shared/lessons';
import { api } from '../../apiClient';

const why = (cause: unknown, fallback: string): string => (cause instanceof Error ? cause.message : fallback);
const times = (count: number): string => (count === 1 ? 'found once' : `found ${count} times`);

/** The lessons worth a look, in two groups. A review that broke wrote a row once, and it taught nothing. */
export function lessonGroups(lessons: Lesson[]): { waiting: Lesson[]; learned: Lesson[] } {
  const real = lessons.filter((one) => one.source !== 'review_infra');
  return {
    waiting: real.filter((one) => one.status === 'draft' || one.status === 'pending'),
    learned: real.filter((one) => one.status === 'verified'),
  };
}

export function VaultLessons({ projectId, onToast }: { projectId: string; onToast: (message: string) => void }): ReactElement {
  const [lessons, setLessons] = useState<Lesson[] | null>(null);
  const [failed, setFailed] = useState('');
  const [busy, setBusy] = useState(false);
  const load = useCallback(async (): Promise<void> => setLessons(await api.lessons(projectId)), [projectId]);
  useEffect(() => {
    load().catch((cause: unknown) => setFailed(why(cause, 'The lessons did not open.')));
  }, [load]);

  const decide = async (lesson: Lesson, status: 'verified' | 'rejected' | 'superseded', check?: string): Promise<void> => {
    setBusy(true);
    try {
      await api.decideLesson(lesson.id, status, check);
      await load();
      onToast(status === 'verified' ? 'Every agent of this project reads it from now on.' : 'No agent reads it.');
    } catch (cause) {
      onToast(why(cause, 'It was not saved.'));
    } finally {
      setBusy(false);
    }
  };

  if (failed) return <p role="alert">{failed}</p>;
  if (!lessons) return <p aria-busy="true">Loading…</p>;
  const { waiting, learned } = lessonGroups(lessons);
  if (waiting.length + learned.length === 0) return <p>Nothing yet. When a review finds a defect, it is written here.</p>;
  return (
    <div className="kp-lessons">
      {waiting.length > 0 && (
        <section aria-label="Waiting">
          <h3>Waiting</h3>
          <p>No agent reads these yet. One is learned when a later review of the same file passes. What touches access, money or sending waits for you.</p>
          <ul>{waiting.map((one) => <Waiting key={one.id} lesson={one} busy={busy} onDecide={decide} />)}</ul>
        </section>
      )}
      {learned.length > 0 && (
        <section aria-label="Learned">
          <h3>Learned</h3>
          <ul>
            {learned.map((one) => (
              <li key={one.id}>
                <Words lesson={one} />
                <button type="button" className="kp-vault-btn" disabled={busy} aria-label={`Stop using: ${one.rule || one.statement}`} onClick={() => void decide(one, 'superseded')}>Stop using it</button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

function Words({ lesson }: { lesson: Lesson }): ReactElement {
  return (
    <div>
      <b>{lesson.rule || lesson.statement}</b>
      <small>{[lesson.file_path, lesson.occurrences > 0 && times(lesson.occurrences)].filter(Boolean).join(' · ')}</small>
      {lesson.regression_test && <small>{lesson.regression_test}</small>}
    </div>
  );
}

function Waiting({ lesson, busy, onDecide }: { lesson: Lesson; busy: boolean; onDecide: (lesson: Lesson, status: 'verified' | 'rejected', check?: string) => Promise<void> }): ReactElement {
  const [check, setCheck] = useState('');
  const proved = Boolean(lesson.regression_test?.trim());
  return (
    <li>
      <Words lesson={lesson} />
      <form onSubmit={(event) => { event.preventDefault(); void onDecide(lesson, 'verified', check.trim() || undefined); }}>
        {!proved && <input className="cc-input" aria-label="How to check it" placeholder="How to check that it is gone" value={check} onChange={(event) => setCheck(event.target.value)} />}
        <button type="submit" className="kp-vault-btn" disabled={busy || (!proved && !check.trim())}>Keep it</button>
        <button type="button" className="kp-vault-btn" disabled={busy} onClick={() => void onDecide(lesson, 'rejected')}>Not a lesson</button>
      </form>
    </li>
  );
}
