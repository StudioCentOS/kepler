import { useState, type ReactElement } from 'react';
import { FlaskConical } from 'lucide-react';
import type { SkillTrialCase } from '../../../../shared/library';
import { api } from '../apiClient';
import { MarkdownView } from '../MarkdownView';
import { StatePill } from './Surface';

const SAID = {
  better: { state: 'ok', text: 'Better with it' },
  same: { state: 'off', text: 'No difference' },
  worse: { state: 'bad', text: 'Worse with it' },
  unknown: { state: 'warn', text: 'Not judged' },
} as const;

/** What the three cases say together, in the words of who has to decide. */
export function trialSummary(cases: Array<Pick<SkillTrialCase, 'verdict'>>): string {
  const count = (verdict: SkillTrialCase['verdict']): number => cases.filter((one) => one.verdict === verdict).length;
  const judged = cases.length - count('unknown');
  if (judged === 0) return 'The model could not judge it. Try again.';
  const start = `Better in ${count('better')} of ${judged}${count('worse') ? `, worse in ${count('worse')}` : ''}.`;
  if (count('worse') >= count('better') && count('worse') > 0) return `${start} As it is, it does more harm than good.`;
  return count('better') === 0 ? `${start} The model already works this way: it may not be needed.` : start;
}

/** Tries a skill on three requests, with it and without it. */
export function SkillTrial({ text }: { text: string }): ReactElement {
  const [cases, setCases] = useState<SkillTrialCase[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState('');
  const run = async (): Promise<void> => {
    setBusy(true);
    setFailed('');
    setCases(null);
    try {
      setCases((await api.trySkill(text)).cases);
    } catch (cause) {
      setFailed(cause instanceof Error ? cause.message : 'It was not tried.');
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="kp-trial" aria-label="Try the skill" aria-busy={busy}>
      <div className="kp-trial-head">
        <p role="status">{busy ? 'Three requests, each answered with the skill and without it. It takes a minute or two.' : cases ? trialSummary(cases) : 'Does it help? The model set for this Kepler reads it and answers three requests, with it and without it.'}</p>
        <button type="button" className="cc-btn" disabled={busy || !text.trim()} onClick={() => void run()}><FlaskConical size={14} aria-hidden="true" /> {busy ? 'Trying it…' : cases ? 'Try again' : 'Try it'}</button>
      </div>
      {failed && <p role="alert">{failed}</p>}
      {cases?.map((one) => (
        <details key={one.ask}>
          <summary><span>{one.ask}</span> <StatePill state={SAID[one.verdict].state}>{SAID[one.verdict].text}</StatePill></summary>
          {one.why && <p>{one.why}</p>}
          <div className="kp-trial-two">
            <div><h3>With the skill</h3><MarkdownView markdown={one.withSkill || 'No answer.'} /></div>
            <div><h3>Without</h3><MarkdownView markdown={one.without || 'No answer.'} /></div>
          </div>
        </details>
      ))}
    </section>
  );
}
