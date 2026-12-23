import { useId, type ReactElement } from 'react';
import type { ClientTurnContext } from '../apiClient';

const count = (n: number, one: string): string => `${n.toLocaleString('en-US')} ${one}${n === 1 ? '' : 's'}`;

/** What stood behind one answer: the notes it read and the blocks of its instructions. */
export function TurnWhyPanel({ context, model }: { context: ClientTurnContext; model?: string }): ReactElement {
  const heading = useId();
  const named = context.notes.filter((note) => note.title);
  const hidden = context.notes.length - named.length;
  return (
    <section className="kp-why" aria-labelledby={heading}>
      <h4 id={heading}>What the model was given</h4>
      <p>
        {model ? `${model}, ` : ''}
        {context.historyTurns === 0 ? 'no earlier messages' : count(context.historyTurns, 'earlier message')}
      </p>

      <h5>Brain notes and lessons</h5>
      {context.notes.length === 0 ? (
        <p>No approved note or lesson applied to this answer.</p>
      ) : (
        <ul>
          {named.map((note, index) => (
            <li key={`${index}-${note.title}`}>
              <span>{note.title}</span>
              <span className="kp-why-meta">{note.scope}, {note.kind.replaceAll('_', ' ')}</span>
            </li>
          ))}
          {hidden > 0 && <li><span>{count(hidden, 'note')} from the owner&apos;s private Brain</span></li>}
        </ul>
      )}

      <h5>Instructions</h5>
      <ul>
        {context.parts.map((part) => (
          <li key={part.name}>
            <span>{part.name}</span>
            <span className="kp-why-meta">{count(part.chars, 'character')}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}
