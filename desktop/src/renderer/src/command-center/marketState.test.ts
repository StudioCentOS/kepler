import { describe, expect, it } from 'vitest';
import { installedSkillSlugs } from './marketState';

describe('installedSkillSlugs', () => {
  it('counts a skill installed from the Market, which lives only in the registry', () => {
    expect(installedSkillSlugs([], [{ slug: 'Frontend-Design' }]).has('frontend-design')).toBe(true);
  });

  it('still counts a skill the Governor ingested', () => {
    expect(installedSkillSlugs([{ slug: 'review' }], []).has('review')).toBe(true);
  });

  it('does not invent a skill nobody installed', () => {
    expect(installedSkillSlugs([{ slug: 'a' }], [{ slug: 'b' }]).has('c')).toBe(false);
  });
});
