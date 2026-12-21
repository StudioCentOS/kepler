import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { END, FILE, generate, isLicenseFile, licenseTexts, repoUrl, rows, section, splice, START, TEXTS } from './notices.mjs';
import { slow } from './testTimeout';

describe('notices', () => {
  it('turns repository fields into https links', () => {
    expect(repoUrl('git+https://github.com/mozilla/pdf.js.git')).toBe('https://github.com/mozilla/pdf.js');
    expect(repoUrl({ type: 'git', url: 'git+ssh://git@git.example/acme/widgets.git', directory: 'packages/a' })).toBe('https://git.example/acme/widgets');
    expect(repoUrl('git@git.example:acme/widgets.git')).toBe('https://git.example/acme/widgets');
    expect(repoUrl('acme/widgets')).toBe('https://github.com/acme/widgets');
    expect(repoUrl('gitlab:acme/widgets')).toBe('https://gitlab.com/acme/widgets');
    expect(repoUrl(undefined)).toBeNull();
  });

  it('lists packages by name, skips what the app leaves out, and falls back to the homepage', () => {
    const licenses = {
      MIT: [
        { name: 'zeta', versions: ['1.0.0'], paths: ['/z'], license: 'MIT' },
        { name: '@napi-rs/canvas-darwin-arm64', versions: ['1.1.1'], paths: ['/n'], license: 'MIT' },
      ],
      'Apache-2.0': [{ name: 'alpha', versions: ['2.0.0', '2.1.0'], paths: ['/a'], license: 'Apache-2.0', homepage: 'https://alpha.example.com' }],
    };
    const read = (dir: string) => (dir === '/z' ? { repository: 'acme/zeta' } : {});
    expect(rows(licenses, read)).toEqual([
      { name: 'alpha', versions: '2.0.0, 2.1.0', license: 'Apache-2.0', url: 'https://alpha.example.com' },
      { name: 'zeta', versions: '1.0.0', license: 'MIT', url: 'https://github.com/acme/zeta' },
    ]);
    expect(rows(licenses, read, ['zeta']).map((r) => r.name)).toEqual(['zeta']);
  });

  it('replaces only the generated part of the file', () => {
    const text = `# Notices\n\nBy hand.\n\n${START}\nold\n${END}\n`;
    const out = splice(text, section([{ name: 'zeta', versions: '1.0.0', license: 'MIT', url: '' }], []));
    expect(out.startsWith('# Notices\n\nBy hand.\n\n')).toBe(true);
    expect(out).toContain('| zeta | 1.0.0 | MIT |  |');
    expect(out).not.toContain('old');
    expect(() => splice('no markers', 'x')).toThrow();
  });

  it('finds licence and notice files', () => {
    expect(['LICENSE', 'license.md', 'LICENCE', 'LICENSE-MIT', 'COPYING', 'NOTICE.txt'].every(isLicenseFile)).toBe(true);
    expect(['README.md', 'licenses.json', 'package.json', 'noticed.js'].some(isLicenseFile)).toBe(false);
  });

  it('collects each package version once and shares identical texts', () => {
    const mit = { name: 'LICENSE', text: 'MIT License\r\n\r\nCopyright (c) Acme\n' };
    const files: Record<string, { manifest: object; files: { name: string; text: string }[] }> = {
      '/a1': { manifest: { version: '1.0.0' }, files: [mit] },
      '/a2': { manifest: { version: '2.0.0' }, files: [{ name: 'LICENSE', text: 'Apache' }, { name: 'NOTICE', text: 'Alpha notice' }] },
      '/z': { manifest: { version: '3.0.0' }, files: [mit] },
      '/b': { manifest: { version: '4.0.0', author: { name: 'Bee' }, repository: 'acme/bare' }, files: [] },
      '/n': { manifest: { version: '1.1.1' }, files: [mit] },
    };
    const out = licenseTexts(
      [
        { MIT: [{ name: 'zeta', versions: ['3.0.0'], paths: ['/z'] }, { name: 'alpha', versions: ['1.0.0', '2.0.0'], paths: ['/a1', '/a2'] }, { name: '@napi-rs/canvas', versions: ['1.1.1'], paths: ['/n'] }] },
        { MIT: [{ name: 'bare', versions: ['4.0.0'], paths: ['/b'], license: 'MIT' }] },
      ],
      (dir: string) => files[dir],
    );
    expect(out).toContain('alpha 1.0.0\nzeta 3.0.0\n');
    expect(out.match(/Copyright \(c\) Acme/g)).toHaveLength(1);
    expect(out).not.toContain('\r');
    expect(out).toContain('--- LICENSE\n\nApache\n\n--- NOTICE\n\nAlpha notice');
    expect(out).toContain('The package has no licence file. Its package.json declares MIT by Bee. Source: https://github.com/acme/bare.');
    expect(out).not.toContain('@napi-rs/canvas');
  });

  // The app ships both files (electron-builder.cjs), so they must list what the app ships. A fresh pnpm notices from
  // the installed packages must leave them as they are; when it doesn't, run pnpm notices and commit the result.
  it('THIRD_PARTY_NOTICES.md and licenses/THIRD_PARTY_LICENSES.txt match a fresh pnpm notices', () => {
    const fresh = generate();
    expect(readFileSync(FILE, 'utf8') === fresh.notices, 'THIRD_PARTY_NOTICES.md is stale: run pnpm notices').toBe(true);
    expect(readFileSync(TEXTS, 'utf8') === fresh.texts, 'licenses/THIRD_PARTY_LICENSES.txt is stale: run pnpm notices').toBe(true);
  }, slow(60_000));
});
