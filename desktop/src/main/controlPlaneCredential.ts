// The control plane's credential, filled in for a launch that did not carry one.
//
// `scripts/start-local.sh` creates the local credential in `$XDG_RUNTIME_DIR/kepler/credential` at
// login and never writes it to disk. `~/.config/KEPLER/control-plane.env` can only hold the one a
// person typed for a remote control plane, so its copy goes stale at the next login: the API then
// answers every call with 403 and the window quietly falls back to the local store, where the model
// menu says "The engine offers no model" and the agent list is empty. `scripts/kepler-desktop` is
// where that copy is replaced with the live one; this module only spares a direct launch (the binary
// run without the launcher, or `pnpm dev`) from starting with no credential at all. A credential
// already in the environment wins, so a developer can point the app at a second local control plane.
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const LOOPBACK = new Set(['127.0.0.1', 'localhost', '[::1]', '::1']);

/** True when the control plane runs on this machine, where the runtime credential is the real one. */
export function isLoopbackControlPlane(url: string | undefined): boolean {
  if (!url?.trim()) return false;
  try {
    return LOOPBACK.has(new URL(url.trim()).hostname);
  } catch {
    return false;
  }
}

/** `$XDG_RUNTIME_DIR/kepler/credential`, the file `start-local.sh` creates and the API reads. */
export function runtimeCredentialPath(env: NodeJS.ProcessEnv): string {
  const runtime = env.XDG_RUNTIME_DIR?.trim();
  return join(runtime || `/run/user/${process.getuid?.() ?? 0}`, 'kepler', 'credential');
}

const readText = (path: string): string | null => {
  try {
    return readFileSync(path, 'utf8');
  } catch {
    return null;
  }
};

/**
 * Sets the runtime credential when the control plane is local and the launch carried none. Returns
 * the value it adopted, or `null` when nothing changed. The value is never logged.
 */
export function adoptRuntimeCredential(
  env: NodeJS.ProcessEnv = process.env,
  read: (path: string) => string | null = readText,
): string | null {
  if (!isLoopbackControlPlane(env.KEPLER_CONTROL_PLANE_URL)) return null;
  if (env.KEPLER_DESKTOP_CREDENTIAL?.trim()) return null;
  const live = read(runtimeCredentialPath(env))?.trim();
  if (!live) return null;
  env.KEPLER_DESKTOP_CREDENTIAL = live;
  return live;
}

/**
 * The origin sign-in requests go to, or null when no control plane is configured.
 * Any configured http(s) origin qualifies: the Electron bridge sends auth paths there so
 * the Rust user store is the one authority, while every other path keeps using the worker.
 */
export function controlPlaneAuthOrigin(env: NodeJS.ProcessEnv = process.env): string | null {
  const raw = env.KEPLER_CONTROL_PLANE_URL?.trim();
  if (!raw) return null;
  try {
    const url = new URL(raw);
    if (url.protocol !== 'http:' && url.protocol !== 'https:') return null;
    return url.origin;
  } catch {
    return null;
  }
}


/** The two registries of the web: the control plane reads them, for the browser and for this app alike. */
const REGISTRIES = ['/desktop/tools/mcp-registry', '/desktop/tools/open-vsx'];

/**
 * True for the tools that look at this machine (updates, GitHub CLI, Docker). Those run in the
 * main process and never go to the control plane, even when one is configured (R8.0 bridge flip).
 */
export function isDesktopToolsPath(path: string): boolean {
  if (REGISTRIES.includes(path.split('?')[0]!)) return false;
  return path === '/desktop/tools' || path.startsWith('/desktop/tools/');
}


