// Kepler's Content-Security-Policy. A packaged build sends it as a header on every app://kepler response (appProtocol.ts),
// built from the control plane this computer is on, so the page can talk to that control plane and nothing else: the
// model providers, integrations, voice, uploads to other hosts and a Captain PDF's preview all go through the control plane
// or the main process. blob: and data: let the page read files it already holds. Images and
// media may come from any https host, because documents, Kepler Agent replies, Slack bot icons and Capy's file links
// name hosts no list can know. The development server writes the looser development policy into index.html instead
// (scripts/rendererCsp.ts), so it can reach Vite's HMR websocket and a local backend.

const DEV_LOCAL = ['http://127.0.0.1:*', 'ws://127.0.0.1:*', 'http://localhost:*', 'ws://localhost:*'];

/** The origins of the deployment at `url`: http(s) for uploads and the storage links, ws(s) for its client. None for anything else. A self-hosted one on this computer is plain http and ws (session.ts allows that only on loopback), which img-src and media-src name on their own. */
export function deploymentSources(url: string): string[] {
  let u: URL;
  try {
    u = new URL(url);
  } catch {
    return [];
  }
  if ((u.protocol !== 'https:' && u.protocol !== 'http:') || !/^[a-z0-9.-]+(:\d+)?$|^\[[0-9a-f:.]+\](:\d+)?$/i.test(u.host)) return [];
  return [u.origin, `${u.protocol === 'https:' ? 'wss' : 'ws'}://${u.host}`];
}

/** The policy for a page on the deployment at `url` ('' before there is one). `dev` is the development server's. */
export function rendererCsp(url: string, { dev = false } = {}): string {
  const deployment = deploymentSources(url);
  const reach = dev ? ['https:', 'wss:', ...DEV_LOCAL] : deployment;
  const plain = dev ? DEV_LOCAL.filter((s) => s.startsWith('http:')) : deployment.filter((s) => s.startsWith('http:'));
  return [
    "default-src 'self'",
    "script-src 'self' 'wasm-unsafe-eval'",
    "worker-src 'self' blob:",
    "style-src 'self' 'unsafe-inline'",
    "font-src 'self'",
    ['img-src', "'self'", 'data:', 'blob:', 'https:', ...plain].join(' '),
    ['media-src', "'self'", 'blob:', 'https:', ...plain].join(' '),
    ['connect-src', "'self'", 'blob:', 'data:', ...reach].join(' '),
    "frame-src 'none'",
    "object-src 'none'",
    "base-uri 'none'",
    "form-action 'none'",
    ...(dev ? [] : ["frame-ancestors 'none'"]),
  ].join('; ');
}
