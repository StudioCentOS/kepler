import { canReplaceLauncherAppImage } from './verifiedAppImageUpdate';
import { app, BrowserWindow } from 'electron';
import {
  COMMAND_CENTER_API_PREFIX,
  COMMAND_CENTER_STREAM_CHANNEL,
  COMMAND_CENTER_STREAM_EVENT,
  COMMAND_CENTER_STREAM_CANCEL,
} from '../shared/commandCenterDesktop';
import { ipcHandle, ipcOn } from './guard';
import { controlPlaneAuthOrigin, isDesktopToolsPath } from './controlPlaneCredential';
import { answerWorkspaceTool } from './workspaceTools';
import { startBrowserLogin } from './browserLogin';

const supportedMethods = new Set(['GET', 'POST', 'PUT', 'PATCH', 'DELETE']);

/** The fields both the plain request and the stream handler accept, checked once. */
function parseRequest(input: unknown): { path: string; method: string; authorization: string | null; body?: string } {
  if (!input || typeof input !== 'object') throw new Error('Invalid API request');
  const { path, method: verb, authorization, body } = input as Record<string, unknown>;
  if (typeof path !== 'string' || path.length > 8192 || !path.startsWith('/') ||
      typeof verb !== 'string' || !supportedMethods.has(verb) ||
      (authorization !== null && (typeof authorization !== 'string' || !/^Bearer [\w.-]{1,2048}$/.test(authorization))) ||
      (body !== undefined && (typeof body !== 'string' || Buffer.byteLength(body) > 1024 * 1024 || verb === 'GET'))) {
    throw new Error('Invalid API request');
  }
  return { path, method: verb, authorization, body };
}

export function registerCommandCenterApi(isMain: (window: BrowserWindow | null) => boolean): void {
  const tool = (method: string, path: string) =>
    answerWorkspaceTool({ version: app.getVersion(), autoInstallSupported: canReplaceLauncherAppImage() }, method, path);
  /** The streams still running, so a window that goes away stops the model instead of leaving it writing. */
  const streams = new Map<string, AbortController>();

  ipcHandle('command-center:browser-sign-in', async ({ sender }) => {
    if (!isMain(BrowserWindow.fromWebContents(sender))) throw new Error('The Command Center is available in the main window.');
    const origin = controlPlaneAuthOrigin(process.env);
    if (!origin) throw new Error('The Command Center needs a configured control plane.');
    return startBrowserLogin(origin);
  });

  ipcHandle('command-center:request', async ({ sender }, input: unknown) => {
    if (!isMain(BrowserWindow.fromWebContents(sender))) throw new Error('The Command Center is available in the main window.');
    const { path, method, authorization, body } = parseRequest(input);

    // R8.0 bridge flip: with a control plane configured, every Command Center
    // path goes straight there (the Rust handlers own the whole surface).
    // Electron-local
    // desktop tools stay in the main process. Without a control plane, the
    // embedded worker answers as before.
    const rustOrigin = controlPlaneAuthOrigin(process.env);
    if (isDesktopToolsPath(path)) return tool(method, path);
    if (rustOrigin) {
      const target = new URL(COMMAND_CENTER_API_PREFIX + path, rustOrigin);
      const headers = new Headers({ 'X-Kepler-Client': '1' });
      if (authorization) headers.set('Authorization', authorization);
      // The desktop session is opened with the loopback credential, not a bearer token.
      if (path === '/desktop/session') {
        const credential = process.env.KEPLER_DESKTOP_CREDENTIAL?.trim();
        if (credential) headers.set('x-kepler-desktop-credential', credential);
      }
      if (body !== undefined) headers.set('Content-Type', 'application/json');
      const response = await fetch(target, { method, headers, body, redirect: 'error' });
      return { status: response.status, text: await response.text() };
    }

    // No control plane configured and not a local tools path: there is no
    // embedded backend anymore (R8.1), so say so instead of hanging.
    throw new Error('The Command Center needs a configured control plane.');
  });

  /**
   * The stream the plain path would buffer: the answer arrives as server-sent events, and waiting for
   * `response.text()` means the whole answer lands at once, after the model has finished. Here each chunk
   * is forwarded to the window while the invoke is still pending, so the answer is drawn as it is written.
   * A non-200 answer is a plain JSON error, forwarded the same way for the caller to read.
   */
  ipcHandle(COMMAND_CENTER_STREAM_CHANNEL, async ({ sender }, input: unknown) => {
    if (!isMain(BrowserWindow.fromWebContents(sender))) throw new Error('The Command Center is available in the main window.');
    const { path, method, authorization, body } = parseRequest(input);
    const id = (input as { id?: unknown }).id;
    if (typeof id !== 'string' || !/^[\w-]{1,64}$/.test(id)) throw new Error('Invalid stream id');
    const send = (event: Record<string, unknown>) => {
      if (!sender.isDestroyed()) sender.send(COMMAND_CENTER_STREAM_EVENT, { id, ...event });
    };

    // Same routing as the plain handler (R8.0): desktop tools stay local,
    // everything else goes to the configured control plane when there is one.
    const rustOrigin = controlPlaneAuthOrigin(process.env);
    let target: URL;
    const headers = new Headers({ Accept: 'text/event-stream', 'X-Kepler-Client': '1' });
    if (isDesktopToolsPath(path)) {
      const { status, text } = await tool(method, path);
      send({ status, text });
      return { status };
    }
    if (rustOrigin) {
      target = new URL(COMMAND_CENTER_API_PREFIX + path, rustOrigin);
      if (path === '/desktop/session') {
        const credential = process.env.KEPLER_DESKTOP_CREDENTIAL?.trim();
        if (credential) headers.set('x-kepler-desktop-credential', credential);
      }
    } else {
      send({ error: 'The Command Center needs a configured control plane.' });
      return { status: 0 };
    }
    if (!target.pathname.startsWith(COMMAND_CENTER_API_PREFIX + '/')) throw new Error('Invalid API route');
    if (authorization) headers.set('Authorization', authorization);
    if (body !== undefined) headers.set('Content-Type', 'application/json');

    let response: Response;
    const controller = new AbortController();
    streams.set(id, controller);
    try {
      response = await fetch(target, { method, headers, body, redirect: 'error', signal: controller.signal });
    } catch (error) {
      streams.delete(id);
      send({ error: `The workspace backend is unreachable: ${error instanceof Error ? error.message : String(error)}` });
      return { status: 0 };
    }
    if (!response.ok || !response.body) {
      streams.delete(id);
      const text = await response.text().catch(() => '');
      send({ status: response.status, text });
      return { status: response.status };
    }
    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        send({ chunk: decoder.decode(value, { stream: true }) });
      }
      send({ done: true });
    } catch (error) {
      if (!controller.signal.aborted) send({ error: error instanceof Error ? error.message : String(error) });
    } finally {
      streams.delete(id);
      reader.releaseLock();
    }
    return { status: response.status };
  });

  ipcOn(COMMAND_CENTER_STREAM_CANCEL, (event, id: unknown) => {
    if (!isMain(BrowserWindow.fromWebContents(event.sender))) return;
    if (typeof id === 'string') streams.get(id)?.abort();
  });
}
