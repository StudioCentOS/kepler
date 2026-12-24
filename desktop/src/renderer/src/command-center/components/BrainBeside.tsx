import { useEffect, useState, type ReactElement } from 'react';
import { api } from '../apiClient';

type Answer = Awaited<ReturnType<typeof api.askBrainBeside>>;

/** What a Brain that lives elsewhere answers to the same search. It is read there each time and kept nowhere here. */
export function BrainBeside({ query }: { query: string }): ReactElement | null {
  const [answer, setAnswer] = useState<Answer | null>(null);
  const [state, setState] = useState<'asking' | 'told' | 'silent'>('asking');
  const typed = query.trim();
  // Empty when it is not a search for it: too short, or a tag of these notes.
  const question = typed.length < 3 || typed.startsWith('#') ? '' : typed;

  useEffect(() => {
    if (!question) return undefined;
    let live = true;
    setState('asking');
    // Only a search that rests is sent: every letter would be a question to another machine.
    const timer = window.setTimeout(() => {
      api.askBrainBeside(question).then(
        (told) => { if (live) { setAnswer(told); setState(told.problem ? 'silent' : 'told'); } },
        () => { if (live) setState('silent'); },
      );
    }, 500);
    return () => { live = false; window.clearTimeout(timer); };
  }, [question]);

  if (!question || !answer?.name) return null;
  return (
    <section className="kp-beside" aria-label={`In ${answer.name}`}>
      <h3>In {answer.name}</h3>
      {state === 'asking' && <p className="kp-vault-count" role="status">Asking…</p>}
      {state === 'silent' && <p className="kp-vault-count" role="status">{answer.name} does not answer now.</p>}
      {state === 'told' && answer.found.length === 0 && <p className="kp-vault-count" role="status">Nothing found.</p>}
      {state === 'told' && answer.found.map((note, at) => (
        <details key={`${at}-${note.title}`}>
          <summary><b>{note.title}</b>{note.when && <small>{note.when}</small>}</summary>
          <p>{note.text}</p>
        </details>
      ))}
    </section>
  );
}
