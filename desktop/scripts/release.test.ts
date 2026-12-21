import { createRequire } from 'node:module';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

const require = createRequire(import.meta.url);
const { RELEASE_APP_ID, buildConfig } = require('./buildConfig.cjs');
const { releaseProblem } = require('./sign.cjs');

const TEAM = 'RELEASE123';
const IDENTITY = `Developer ID Application: Example Inc (${TEAM})`;
const PRIVATE = { appId: 'com.example.private', signIdentity: 'Developer ID Application: A Person (PRIVATE999)' };

describe('buildConfig', () => {
  it('ships releases as the release id, signed only by the release identity and team', () => {
    expect(buildConfig({ KEPLER_RELEASE: '1', KEPLER_SIGN_IDENTITY: IDENTITY, KEPLER_TEAM_ID: TEAM }, PRIVATE)).toEqual({
      release: true,
      appId: RELEASE_APP_ID,
      signIdentity: IDENTITY,
      teamId: TEAM,
    });
    expect(buildConfig({ KEPLER_RELEASE: '1' }, PRIVATE).signIdentity).toBe('');
  });

  it('refuses another app id for a release', () => {
    expect(() => buildConfig({ KEPLER_RELEASE: '1', KEPLER_APP_ID: 'com.example.private' }, {})).toThrow(/Releases ship as/);
  });

  it('keeps private and local builds as they are', () => {
    expect(buildConfig({}, PRIVATE)).toEqual({ release: false, appId: PRIVATE.appId, signIdentity: PRIVATE.signIdentity, teamId: '' });
    expect(buildConfig({ KEPLER_TEAM_ID: TEAM }, {})).toEqual({ release: false, appId: 'dev.kepler.desktop', signIdentity: '', teamId: '' });
  });

  it('refuses the release id outside a release', () => {
    expect(() => buildConfig({ KEPLER_APP_ID: RELEASE_APP_ID }, {})).toThrow(/only the release workflow builds/);
    expect(() => buildConfig({}, { appId: RELEASE_APP_ID })).toThrow(/only the release workflow builds/);
  });
});

describe('releaseProblem', () => {
  const ok = { appId: RELEASE_APP_ID, identity: IDENTITY, teamId: TEAM, privateBuild: PRIVATE };

  it('accepts the release identity on KEPLER_TEAM_ID', () => {
    expect(releaseProblem(ok)).toBeNull();
    expect(releaseProblem({ ...ok, privateBuild: {} })).toBeNull();
  });

  it('refuses any other app id', () => {
    expect(releaseProblem({ ...ok, appId: 'dev.kepler.desktop' })).toMatch(/Releases ship as/);
    expect(releaseProblem({ ...ok, appId: PRIVATE.appId })).toMatch(/Releases ship as/);
  });

  it('refuses a missing or malformed team', () => {
    expect(releaseProblem({ ...ok, teamId: '' })).toMatch(/KEPLER_TEAM_ID/);
    expect(releaseProblem({ ...ok, teamId: 'release12' })).toMatch(/KEPLER_TEAM_ID/);
  });

  it('refuses an identity that is not a Developer ID', () => {
    expect(releaseProblem({ ...ok, identity: 'kepler Local Signing' })).toMatch(/Developer ID Application/);
    expect(releaseProblem({ ...ok, identity: '' })).toMatch(/Developer ID Application/);
  });

  it('refuses an identity on any other team', () => {
    expect(releaseProblem({ ...ok, identity: 'Developer ID Application: Other Inc (OTHER12345)' })).toMatch(/isn't on team/);
  });

  it("refuses the private build's team even when KEPLER_TEAM_ID names it", () => {
    expect(releaseProblem({ ...ok, identity: PRIVATE.signIdentity, teamId: 'PRIVATE999' })).toMatch(/private builds/);
  });
});

describe('electron-builder config', () => {
  const load = (env: Record<string, string>) => {
    const saved = { ...process.env };
    Object.assign(process.env, env);
    for (const id of [require.resolve('../electron-builder.cjs'), require.resolve('./buildConfig.cjs')]) delete require.cache[id];
    try {
      return require('../electron-builder.cjs');
    } finally {
      for (const key of Object.keys(env)) if (!(key in saved)) delete process.env[key];
      Object.assign(process.env, saved);
    }
  };

  it('keeps the Mac on the latest channel', () => {
    const config = load({ KEPLER_RELEASE: '1', KEPLER_RELEASE_REPO: 'firecrawl/yoji' });
    expect(config.publish).toEqual({ provider: 'github', owner: 'firecrawl', repo: 'yoji', releaseType: 'release' });
    expect(config.mac.publish).toBeUndefined();
  });

  it('gives the unsigned Windows and Linux builds no publish target, so they never update', () => {
    const config = load({ KEPLER_RELEASE: '1' });
    expect(config.win.publish).toBeNull();
    expect(config.linux.publish).toBeNull();
  });

  it('publishes nothing outside a release', () => {
    const config = load({ KEPLER_RELEASE: '' });
    expect(config.publish).toBeNull();
    expect(config.linux.publish).toBeNull();
  });

  it('has what a deb needs and associates Markdown on Windows and Linux only', () => {
    const config = load({});
    const pkg = require('../package.json');
    expect(pkg.homepage).toMatch(/^https:\/\//);
    expect(pkg.desktopName).toBe(`${pkg.name}.desktop`);
    expect(config.linux.maintainer).toMatch(/^.+ <.+@.+>$/);
    for (const os of ['win', 'linux']) expect(config[os].fileAssociations.map((a: { ext: string }) => a.ext)).toEqual(['md', 'markdown']);
    expect(config.fileAssociations).toBeUndefined();
    expect(config.mac.fileAssociations).toBeUndefined();
  });

  it('excludes renderer bundles and keeps the desktop API runtime dependencies', () => {
    const files: string[] = load({}).files;
    const left = files.find((f) => f.startsWith('!node_modules/{'))!.slice('!node_modules/{'.length, -'}{,/**/*}'.length).split(',');
    for (const name of ['@tiptap/core', 'prosemirror-view', 'heic-to', 'lucide-react', 'marked', 'pdfjs-dist']) expect(left).toContain(name);
    for (const name of ['@babel/parser', 'express', 'node-pty']) expect(left).not.toContain(name);
    expect(files).toContain('!**/*.map');
  });

  it('keeps every production dependency imported by the desktop and its API', () => {
    const root = join(import.meta.dirname, '..');
    const deps = Object.keys(require('../package.json').dependencies);
    const imported = new Set<string>();
    for (const dir of ['src/main', 'src/preload', 'src/shared']) {
      for (const file of require('node:fs').readdirSync(join(root, dir), { recursive: true }) as string[]) {
        if (!/\.tsx?$/.test(file) || /\.test\.tsx?$/.test(file)) continue;
        for (const [, spec] of require('node:fs').readFileSync(join(root, dir, file), 'utf8').matchAll(/(?:from |import\()'([^'.][^']*)'/g)) {
          const name = deps.find((d) => spec === d || spec.startsWith(`${d}/`));
          if (name) imported.add(name);
        }
      }
    }
    expect([...imported].sort()).toEqual(['express', 'node-pty']);
  });
});
