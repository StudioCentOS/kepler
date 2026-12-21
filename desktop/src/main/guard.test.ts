import { EventEmitter } from 'node:events';
import { describe, expect, it, vi } from 'vitest';

const openExternal = vi.fn();
const appOn = vi.fn();
const defaultSession = { setPermissionRequestHandler: vi.fn(), setPermissionCheckHandler: vi.fn() };
vi.mock('electron', () => ({ app: { isPackaged: true, on: appOn }, ipcMain: {}, protocol: {}, net: {}, session: { defaultSession }, shell: { openExternal } }));
const { appHome, devToolsAllowed, guardSession, guardWindows, isAppFrame, isAppUrl, openExternal: open, refuseDebugSwitches, uploadAllowed } = await import('./guard');

const HOME = 'app://kepler/index.html';

describe('isAppUrl', () => {
  it('accepts Kepler’s own page on any route', () => {
    expect(isAppUrl(HOME, HOME)).toBe(true);
    expect(isAppUrl(`${HOME}#/tray`, HOME)).toBe(true);
    expect(isAppUrl(`${HOME}?x=1#/quick`, HOME)).toBe(true);
  });

  it('refuses web pages, other local files and odd schemes', () => {
    for (const url of [
      'http://127.0.0.1:5555/evil.html',
      'https://example-deployment-123.example.com/',
      'file:///Users/mara/Downloads/evil.html',
      'file:///Applications/kepler.app/Contents/Resources/app.asar/out/renderer/index.html',
      'file://halcyon.example/share/index.html',
      'app://kepler/blank.html',
      'app://kepler/assets/index.js',
      'app://halcyon/index.html',
      'kepler://kepler/index.html',
      'data:text/html,<script>1</script>',
      'about:blank',
      'javascript:alert(1)',
      '',
      undefined,
    ])
      expect(isAppUrl(url, HOME), String(url)).toBe(false);
  });

  it('is index.html on app://kepler in a packaged build, wherever Kepler is installed', () => {
    expect(appHome()).toBe(HOME);
    expect(isAppUrl(`${HOME}#/quick`)).toBe(true);
  });

  it('in development accepts only the dev server’s origin', () => {
    const dev = 'http://localhost:5173';
    expect(isAppUrl('http://localhost:5173/#/tray', dev)).toBe(true);
    expect(isAppUrl('http://localhost:5174/', dev)).toBe(false);
    expect(isAppUrl('http://127.0.0.1:5173/', dev)).toBe(false);
    expect(isAppUrl(HOME, dev)).toBe(false);
  });
});

describe('isAppFrame', () => {
  it('trusts only the top frame of Kepler’s page', () => {
    expect(isAppFrame({ url: `${HOME}#/`, parent: null }, HOME)).toBe(true);
    expect(isAppFrame({ url: `${HOME}#/`, parent: {} as never }, HOME)).toBe(false);
    expect(isAppFrame({ url: 'http://127.0.0.1:5555/evil.html', parent: null }, HOME)).toBe(false);
    expect(isAppFrame(null, HOME)).toBe(false);
  });
});

describe('openExternal', () => {
  it('hands only web and mail links to the Mac', () => {
    for (const url of ['https://example.com/a?b=1', 'http://example.com', 'mailto:mara@example.com']) expect(open(url), url).toBe(true);
    for (const url of ['file:///etc/passwd', 'javascript:alert(1)', 'x-apple.systempreferences:com.apple.preference.security', 'smb://evil/share', 'kepler://agent/x', 'not a url']) expect(open(url), url).toBe(false);
    expect(openExternal.mock.calls.map((c) => c[0])).toEqual(['https://example.com/a?b=1', 'http://example.com/', 'mailto:mara@example.com']);
  });
});

describe('uploadAllowed', () => {
  it('takes an agent upload grant’s signed Cloud Storage URL', () => {
    expect(uploadAllowed('https://storage.googleapis.com/agent-inbox/u1/file?X-Goog-Signature=abc')).toBe(true);
    expect(uploadAllowed('https://STORAGE.googleapis.com/agent-inbox/u1')).toBe(true);
  });

  it('takes a Capy upload target’s signed S3 URL, and only Capy’s bucket', () => {
    expect(uploadAllowed('https://capy-file-bucket.s3.us-west-2.amazonaws.com/jam/f1/photo.png?X-Amz-Signature=abc')).toBe(true);
    for (const url of ['https://other-bucket.s3.us-west-2.amazonaws.com/jam/f1', 'https://capy-file-bucket.s3.us-west-2.amazonaws.com.evil.example/jam/f1', 'https://s3.us-west-2.amazonaws.com/capy-file-bucket/jam/f1']) expect(uploadAllowed(url), url).toBe(false);
  });

  it('refuses any other host, scheme, port or userinfo', () => {
    for (const url of [
      'https://evil.example/storage.googleapis.com/put',
      'https://storage.googleapis.com.evil.example/put',
      'https://evilstorage.googleapis.com/put',
      'https://bucket.storage.googleapis.com/put',
      'https://storage.googleapis.com./put',
      'https://storage.googleapis.com@example.com/put',
      Object.assign(new URL('https://storage.googleapis.com/put'), { username: 'user', password: 'pass' }).href,
      'https://storage.googleapis.com:8443/put',
      'http://storage.googleapis.com/put',
      'wss://storage.googleapis.com/put',
      'https://example-deployment-123.example.com/api/storage/upload',
      'https://127.0.0.1/put',
      '//storage.googleapis.com/put',
      'not a url',
      '',
    ]) expect(uploadAllowed(url), url).toBe(false);
  });
});

describe('permission requests', () => {
  it('grant the microphone only when the request names audio and nothing else', () => {
    const ses = { setPermissionRequestHandler: vi.fn(), setPermissionCheckHandler: vi.fn() };
    guardSession(ses as never);
    const handler = ses.setPermissionRequestHandler.mock.calls[0]![0] as (wc: unknown, permission: string, done: (ok: boolean) => void, details: object) => void;
    const ask = (permission: string, details: object) => {
      let granted: boolean | undefined;
      handler({}, permission, (ok) => (granted = ok), { isMainFrame: true, requestingUrl: appHome(), ...details });
      return granted;
    };
    expect(ask('media', { mediaTypes: ['audio'] })).toBe(true);
    expect(ask('media', { mediaTypes: ['audio', 'video'] })).toBe(false);
    expect(ask('media', { mediaTypes: ['video'] })).toBe(false);
    expect(ask('media', { mediaTypes: [] })).toBe(false);
    expect(ask('media', {})).toBe(false);
    expect(ask('media', { mediaTypes: ['audio'], requestingUrl: 'https://example.com/' })).toBe(false);
    expect(ask('fullscreen', {})).toBe(true);
    expect(ask('geolocation', {})).toBe(false);
  });
});

describe('DevTools in a packaged build', () => {
  it('are off, and any window that opens them has them closed at once', () => {
    expect(devToolsAllowed).toBe(false);
    guardWindows();
    const created = appOn.mock.calls.find(([event]) => event === 'web-contents-created')![1] as (e: unknown, wc: unknown) => void;
    const wc = Object.assign(new EventEmitter(), { setWindowOpenHandler: vi.fn(), closeDevTools: vi.fn() });
    created({}, wc);
    wc.emit('devtools-opened');
    expect(wc.closeDevTools).toHaveBeenCalledOnce();
  });
});

describe('debugger switches in a packaged build', () => {
  it('are stripped and named, whatever else the launch carries', () => {
    const switches = new Set(['remote-debugging-port', 'remote-debugging-pipe', 'js-flags', 'renderer-cmd-prefix', 'quick-add', 'enable-features']);
    const commandLine = { hasSwitch: (s: string) => switches.has(s), removeSwitch: (s: string) => void switches.delete(s) };
    expect(refuseDebugSwitches(commandLine)).toEqual(['remote-debugging-port', 'remote-debugging-pipe', 'js-flags', 'renderer-cmd-prefix']);
    expect([...switches]).toEqual(['quick-add', 'enable-features']);
  });

  it('leave a clean launch alone', () => {
    const removeSwitch = vi.fn();
    expect(refuseDebugSwitches({ hasSwitch: () => false, removeSwitch })).toEqual([]);
    expect(removeSwitch).not.toHaveBeenCalled();
  });
});
