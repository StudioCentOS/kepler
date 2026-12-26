import { expect, it } from 'vitest';
import type { Lesson } from '../../../../../shared/lessons';
import { lessonGroups } from './VaultLessons';

const lesson = (id: string, status: Lesson['status'], source = 'review'): Lesson => ({ id, status, source, statement: '', evidence: '', regression_test: null, reviewer: null, rule: id, file_path: 'a.rs', occurrences: 1, updated_at: '' });

it('shows what waits and what the agents read, and leaves out the reviews that broke', () => {
  const { waiting, learned } = lessonGroups([lesson('a', 'draft'), lesson('b', 'draft', 'review_infra'), lesson('c', 'verified'), lesson('d', 'rejected'), lesson('e', 'superseded'), lesson('f', 'pending', 'manual')]);
  expect(waiting.map((one) => one.id)).toEqual(['a', 'f']);
  expect(learned.map((one) => one.id)).toEqual(['c']);
});
