import { describe, expect, it } from 'vitest';
import { allowed, check, disallowed } from './licenses.mjs';
import { slow } from './testTimeout';

describe('licence allowlist', () => {
  it('allows permissive licences and SPDX expressions with an allowed branch', () => {
    expect(allowed('a', 'MIT')).toBe(true);
    expect(allowed('a', '(MIT OR GPL-3.0)')).toBe(true);
    expect(allowed('a', 'MIT AND BSD-3-Clause')).toBe(true);
    expect(allowed('a', 'MIT AND GPL-3.0')).toBe(false);
    expect(allowed('heic-to', 'LGPL-3.0')).toBe(true);
    expect(allowed('other', 'LGPL-3.0')).toBe(false);
  });

  it('refuses unknown and proprietary licences', () => {
    const licenses = {
      MIT: [{ name: 'fine', versions: ['1.0.0'], license: 'MIT' }],
      Unknown: [{ name: '@anthropic-ai/claude-agent-sdk', versions: ['0.3.323'] }],
      'SEE LICENSE IN LICENSE.md': [{ name: 'closed', versions: ['2.0.0'], license: 'SEE LICENSE IN LICENSE.md' }],
      'GPL-3.0': [{ name: 'copyleft', versions: ['1.0.0'], license: 'GPL-3.0' }],
    };
    expect(disallowed(licenses)).toEqual(['@anthropic-ai/claude-agent-sdk@0.3.323 (Unknown)', 'closed@2.0.0 (SEE LICENSE IN LICENSE.md)', 'copyleft@1.0.0 (GPL-3.0)']);
    expect(disallowed(licenses, ['fine', 'copyleft'])).toEqual(['copyleft@1.0.0 (GPL-3.0)']);
  });

  it('every package the Mac app ships is on the allowlist', () => {
    expect(check()).toEqual([]);
  }, slow(60_000));
});
