import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { describe, expect, it, vi } from 'vitest';

const handlers = new Map<string, (req: { url: string }) => Promise<Response>>();
const registered: unknown[] = [];
const fetched: string[] = [];
vi.mock('electron', () => ({
  protocol: { registerSchemesAsPrivileged: (schemes: unknown[]) => registered.push(...schemes) },
  net: { fetch: async (url: string) => (fetched.push(url), url.endsWith('missing.js') ? Promise.reject(new Error('net::ERR_FILE_NOT_FOUND')) : new Response('ok')) },
}));
const { APP_PAGE, appFile, holdPages, pagesReach, registerAppScheme, rendererDir, serveApp } = await import('./appProtocol');
const { rendererCsp } = await import('./csp');

const ROOT = resolve('/Applications/kepler.app/Contents/Resources/app.asar/out/renderer');

describe('appFile', () => {
  it('serves Kepler’s page and its assets from the renderer folder', () => {
    expect(appFile(APP_PAGE, ROOT)).toBe(join(ROOT, 'index.html'));
    expect(appFile(`${APP_PAGE}#/quick`, ROOT)).toBe(join(ROOT, 'index.html'));
    expect(appFile('app://kepler/assets/pdf.worker.min-Bx1.mjs?v=1', ROOT)).toBe(join(ROOT, 'assets', 'pdf.worker.min-Bx1.mjs'));
    expect(appFile('app://kepler/assets/My%20Font.woff2', ROOT)).toBe(join(ROOT, 'assets', 'My Font.woff2'));
  });

  it('never reaches a file outside the renderer folder', () => {
    for (const url of ['app://kepler/../../../../etc/passwd', 'app://kepler/%2e%2e/%2e%2e/%2e%2e/etc/passwd', 'app://kepler/%2fetc%2fpasswd'])
      expect(appFile(url, ROOT), url).toBe(join(ROOT, 'etc', 'passwd'));
    for (const url of [
      'app://kepler/..%2f..%2f..%2f..%2fetc%2fpasswd',
      'app://kepler/assets/..%2f..%2f..%2fmain%2findex.js',
      'app://kepler/..%5c..%5c..%5cmain%5cindex.js',
      'app://kepler/index.html%00.png',
      'app://kepler/%E0%A4%A',
      'app://kepler/',
      'app://kepler',
    ])
      expect(appFile(url, ROOT), url).toBeNull();
    expect(appFile('app://kepler/..%2frenderer-old%2findex.html', ROOT)).toBeNull();
  });

  it('answers only app://kepler', () => {
    for (const url of ['app://halcyon/index.html', 'file:///etc/passwd', pathToFileURL(join(ROOT, 'index.html')).href, 'https://kepler/index.html', 'kepler://kepler/index.html', 'not a url'])
      expect(appFile(url, ROOT), url).toBeNull();
  });
});

describe('the app: scheme', () => {
  it('is standard and secure, with fetch and the code cache', () => {
    registerAppScheme();
    expect(registered).toEqual([{ scheme: 'app', privileges: { standard: true, secure: true, supportFetchAPI: true, codeCache: true } }]);
  });

  it('serves files from the renderer folder, a 404 for anything else, and each session once', async () => {
    const ses = { protocol: { handle: vi.fn((scheme: string, fn: (req: { url: string }) => Promise<Response>) => handlers.set(scheme, fn)) } };
    serveApp(ses as never);
    serveApp(ses as never);
    expect(ses.protocol.handle).toHaveBeenCalledTimes(1);
    const serve = handlers.get('app')!;
    expect((await serve({ url: `${APP_PAGE}#/` })).status).toBe(200);
    expect(fetched.at(-1)).toBe(pathToFileURL(join(rendererDir(), 'index.html')).href);
    fetched.length = 0;
    for (const url of ['app://kepler/..%2f..%2f..%2fetc%2fpasswd', 'app://kepler/..%2f..%2fmain%2findex.js', 'app://halcyon/index.html']) expect((await serve({ url })).status, url).toBe(404);
    expect(fetched).toEqual([]);
    expect((await serve({ url: 'app://kepler/assets/missing.js' })).status).toBe(404);
  });

  it('sends every file with the policy for the deployment this computer is on, and says when that changed', async () => {
    const serve = handlers.get('app')!;
    const csp = async (url: string) => (await serve({ url })).headers.get('Content-Security-Policy');
    expect(await csp(APP_PAGE)).toBe(rendererCsp(''));
    expect(pagesReach('https://kepler.example.com')).toBe(true);
    for (const url of [APP_PAGE, 'app://kepler/blank.html', 'app://kepler/assets/pdf.worker.min-Bx1.mjs']) expect(await csp(url), url).toBe(rendererCsp('https://kepler.example.com'));
    expect(pagesReach('https://kepler.example.com/')).toBe(false);
    expect(pagesReach('http://127.0.0.1:3210')).toBe(true);
    expect(await csp(APP_PAGE)).toContain('connect-src \'self\' blob: data: http://127.0.0.1:3210 ws://127.0.0.1:3210;');
    pagesReach('');
  });

  it('holds Kepler’s page until the storage copy is done, but never the blank page the copy uses', async () => {
    const serve = handlers.get('app')!;
    let done!: () => void;
    holdPages(new Promise<void>((r) => (done = r)));
    let page = false;
    void serve({ url: APP_PAGE }).then(() => (page = true));
    expect((await serve({ url: 'app://kepler/blank.html' })).status).toBe(200);
    await new Promise((r) => setTimeout(r, 10));
    expect(page).toBe(false);
    done();
    await vi.waitFor(() => expect(page).toBe(true));
    holdPages(Promise.reject(new Error('copy failed')));
    expect((await serve({ url: APP_PAGE })).status).toBe(200);
  });
});
