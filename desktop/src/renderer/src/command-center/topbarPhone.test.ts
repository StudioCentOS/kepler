import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

const css = readFileSync(new URL('./commandCenter.css', import.meta.url), 'utf8');

describe('the top bar on a phone', () => {
  it('lets the Review button and history arrows give way instead of overlapping the right side', () => {
    const rule = /@media \(max-width: 520px\) \{[^}]*Open Review and Changes[^}]*\}/.exec(css);
    expect(rule).not.toBeNull();
    // The arrows give way sooner, in every window under a tablet.
    expect(css).toMatch(/@media \(max-width: 767px\) \{\s*\.kp-topbar :is\(\[aria-label='Back'\], \[data-name='Back'\], \[aria-label='Forward'\], \[data-name='Forward'\]\) \{ display: none; \}/);
    expect(css).toMatch(/\.kp-topbar \.kp-topbar-right \{ flex-shrink: 0; \}/);
  });
});
