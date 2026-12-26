/** What this browser can do about notifications while Kepler is closed. */
export type PushSupport = 'ready' | 'blocked' | 'needs_home_screen' | 'needs_https' | 'missing';

interface PushWindow {
  isSecureContext: boolean;
  navigator: { serviceWorker?: unknown; userAgent: string; maxTouchPoints?: number };
  PushManager?: unknown;
  Notification?: { permission: string };
}

export function pushSupport(page: PushWindow): PushSupport {
  if (!page.isSecureContext) return 'needs_https';
  const { navigator } = page;
  if (!navigator.serviceWorker || !page.PushManager || !page.Notification) {
    // An iPad says it is a Mac, one with a touch screen.
    const apple = /iPhone|iPad|iPod/.test(navigator.userAgent) || (/Macintosh/.test(navigator.userAgent) && (navigator.maxTouchPoints ?? 0) > 1);
    return apple ? 'needs_home_screen' : 'missing';
  }
  return page.Notification.permission === 'denied' ? 'blocked' : 'ready';
}

export const PUSH_HELP: Record<Exclude<PushSupport, 'ready'>, string> = {
  blocked: 'This browser blocks the notifications of Kepler. Allow them in the settings of the site, then come back.',
  needs_home_screen: 'On iPhone and iPad, add Kepler to the Home Screen and open it from there.',
  needs_https: 'A browser allows them only on an address that starts with https, or on this computer.',
  missing: 'This browser cannot receive them.',
};

export function keyBytes(base64url: string): Uint8Array<ArrayBuffer> {
  const text = atob(base64url.replaceAll('-', '+').replaceAll('_', '/'));
  return Uint8Array.from(text, (letter) => letter.charCodeAt(0));
}

/** A name a person knows a device by: "Chrome on Linux". */
export function deviceName(userAgent: string | null): string {
  const has = (part: RegExp): boolean => part.test(userAgent ?? '');
  const browser = has(/Edg\//) ? 'Edge' : has(/Firefox\//) ? 'Firefox' : has(/Chrome\/|CriOS\//) ? 'Chrome' : has(/Safari\//) ? 'Safari' : 'Browser';
  const system = has(/iPhone/) ? 'iPhone' : has(/iPad/) ? 'iPad' : has(/Android/) ? 'Android' : has(/Windows/) ? 'Windows' : has(/Mac OS/) ? 'Mac' : has(/Linux/) ? 'Linux' : '';
  return system ? `${browser} on ${system}` : browser;
}

const registration = (): Promise<ServiceWorkerRegistration | undefined> => navigator.serviceWorker.getRegistration('/');

export const thisDevice = async (): Promise<PushSubscription | null> => (await (await registration())?.pushManager.getSubscription()) ?? null;

/** Asks the person, then the push service of the browser. `null` when the person says no. */
export async function subscribeDevice(publicKey: string): Promise<PushSubscription | null> {
  if ((await Notification.requestPermission()) !== 'granted') return null;
  await navigator.serviceWorker.register('/push-worker.js', { scope: '/' });
  const { pushManager } = await navigator.serviceWorker.ready;
  // One made with an older key of the server would never be delivered.
  await (await pushManager.getSubscription())?.unsubscribe();
  return pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: keyBytes(publicKey) });
}
