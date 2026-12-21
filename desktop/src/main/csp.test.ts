import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative, sep } from 'node:path';
import { describe, expect, it } from 'vitest';
import { deploymentSources, rendererCsp } from './csp';

const parse = (policy: string) => new Map(policy.split(';').map((d) => d.trim().split(/\s+/)).map(([name, ...sources]) => [name!, sources]));
const shipped = (url: string) => parse(rendererCsp(url));

const DEPLOYMENTS = ['', 'https://kepler.example.com', 'https://kepler.studiocentos.com', 'https://plane.example.com:8443/', 'http://127.0.0.1:8080', 'http://localhost:8080', 'http://[::1]:8080'];

/** What each directive may hold besides the deployment's own origins: a source not listed here fails. */
const ALLOWED: Record<string, string[]> = {
  'default-src': ["'self'"],
  'script-src': ["'self'", "'wasm-unsafe-eval'"],
  'worker-src': ["'self'", 'blob:'],
  'style-src': ["'self'", "'unsafe-inline'"],
  'font-src': ["'self'"],
  'img-src': ["'self'", 'data:', 'blob:', 'https:'],
  'media-src': ["'self'", 'blob:', 'https:'],
  'connect-src': ["'self'", 'blob:', 'data:'],
  'frame-src': ["'none'"],
  'object-src': ["'none'"],
  'base-uri': ["'none'"],
  'form-action': ["'none'"],
  'frame-ancestors': ["'none'"],
};

describe('the packaged renderer’s Content-Security-Policy', () => {
  it('reaches the control plane it is on, over https and wss, and no other host', () => {
    const policy = shipped('https://kepler.studiocentos.com');
    expect(policy.get('connect-src')).toEqual(["'self'", 'blob:', 'data:', 'https://kepler.studiocentos.com', 'wss://kepler.studiocentos.com']);
    expect(policy.get('img-src')).toEqual(["'self'", 'data:', 'blob:', 'https:']);
    expect(policy.get('media-src')).toEqual(["'self'", 'blob:', 'https:']);
  });

  it('reaches a self-hosted deployment at its own host and port, and one on this computer over http and ws', () => {
    expect(shipped('https://plane.example.com:8443/').get('connect-src')).toEqual(["'self'", 'blob:', 'data:', 'https://plane.example.com:8443', 'wss://plane.example.com:8443']);
    const local = shipped('http://127.0.0.1:3210');
    expect(local.get('connect-src')).toEqual(["'self'", 'blob:', 'data:', 'http://127.0.0.1:3210', 'ws://127.0.0.1:3210']);
    expect(local.get('img-src')).toContain('http://127.0.0.1:3210');
    expect(local.get('media-src')).toContain('http://127.0.0.1:3210');
  });

  it('reaches no network before there is a deployment', () => {
    expect(shipped('').get('connect-src')).toEqual(["'self'", 'blob:', 'data:']);
  });

  it('never gains a wildcard: every directive holds only its listed sources and the deployment’s origins', () => {
    for (const url of DEPLOYMENTS) {
      const policy = shipped(url), own = deploymentSources(url);
      expect([...policy.keys()].sort(), url).toEqual(Object.keys(ALLOWED).sort());
      for (const [name, sources] of policy) {
        expect(sources.join(' '), `${url} ${name}`).not.toContain('*');
        const extra = sources.filter((s) => !ALLOWED[name]!.includes(s));
        const deploymentOk = ['connect-src', 'img-src', 'media-src'].includes(name);
        expect(extra.filter((s) => !(deploymentOk && own.includes(s))), `${url} ${name}`).toEqual([]);
      }
      expect(policy.get('connect-src')!.filter((s) => /^[a-z-]+:$/.test(s)), url).toEqual(['blob:', 'data:']);
    }
  });

  it('turns off frames, plugins, <base> and form posts, and can’t be framed', () => {
    const policy = shipped('https://kepler.studiocentos.com');
    for (const name of ['frame-src', 'object-src', 'base-uri', 'form-action', 'frame-ancestors']) expect(policy.get(name), name).toEqual(["'none'"]);
    expect(policy.get('script-src')).toEqual(["'self'", "'wasm-unsafe-eval'"]);
  });

  it('names nothing for a URL that isn’t a web origin, so nothing can be written into the policy', () => {
    for (const url of ['not a url', 'javascript:alert(1)', 'file:///etc/passwd', 'wss://kepler.studiocentos.com', "https://x.example.com; script-src 'unsafe-eval'", 'https://x.example.com%3B%20script-src%20*', 'https://*.kepler.example.com'])
      expect(deploymentSources(url), url).toEqual([]);
    expect(rendererCsp("https://x.example.com; script-src 'unsafe-eval'")).toBe(rendererCsp(''));
  });

  it('lets the development server reach Vite’s HMR websocket and a local backend', () => {
    const dev = parse(rendererCsp('', { dev: true }));
    expect(dev.get('connect-src')).toEqual(["'self'", 'blob:', 'data:', 'https:', 'wss:', 'http://127.0.0.1:*', 'ws://127.0.0.1:*', 'http://localhost:*', 'ws://localhost:*']);
    expect(dev.has('frame-ancestors')).toBe(false);
  });
});

const ROOT = join(__dirname, '../..');
const files = (dir: string): string[] => readdirSync(dir).flatMap((name) => {
  const path = join(dir, name);
  return statSync(path).isDirectory() ? files(path) : /\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name) ? [path] : [];
});
/** What the page bundles: the renderer, the shared code, and each @private/<name> it imports when this checkout has it. */
function pageSources(): string[] {
  const own = [...files(join(ROOT, 'src/renderer/src')), ...files(join(ROOT, 'src/shared'))];
  const seams = new Set(own.flatMap((f) => [...readFileSync(f, 'utf8').matchAll(/from '@private\/(\w+)'/g)].map((m) => m[1]!)));
  return [...own, ...[...seams].map((name) => join(ROOT, 'private', `${name}.ts`)).filter(existsSync)];
}

/**
 * Every place the page's own code opens a request goes to the control plane too. A new one fails here: point it at the control plane, or move it to the main process, before adding it.
 */
const REQUESTS: Record<string, string> = {
  'src/renderer/src/command-center/apiClient.ts': 'fetch: the web edition’s same-origin /api/v1; desktop uses the main-process bridge',
};

describe('what the page connects to', () => {
  it('uses only the documented renderer request paths', () => {
    const found = pageSources().filter((f) => /(^|[^.\w])fetch\(|new WebSocket|\bEventSource\b|XMLHttpRequest|sendBeacon|RTCPeerConnection|getDocument\(\{[^}]*\burl\b/m.test(readFileSync(f, 'utf8')));
    expect(found.map((f) => relative(ROOT, f).split(sep).join('/')).sort()).toEqual(Object.keys(REQUESTS).sort());
  });

});
