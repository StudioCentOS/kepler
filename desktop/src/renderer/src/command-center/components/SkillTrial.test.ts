import { expect, it } from 'vitest';
import { trialSummary } from './SkillTrial';

const of = (...verdicts: Array<'better' | 'same' | 'worse' | 'unknown'>) => trialSummary(verdicts.map((verdict) => ({ verdict })));

it('says whether a skill is worth keeping, and counts only what was judged', () => {
  expect(of('better', 'better', 'same')).toBe('Better in 2 of 3.');
  expect(of('better', 'unknown', 'better')).toBe('Better in 2 of 2.');
  expect(of('same', 'same', 'same')).toContain('may not be needed');
  expect(of('worse', 'better', 'same')).toContain('more harm than good');
  expect(of('better', 'better', 'worse')).toBe('Better in 2 of 3, worse in 1.');
  expect(of('unknown', 'unknown', 'unknown')).toContain('could not judge');
});
