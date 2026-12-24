import { expect, it } from 'vitest';
import { deviceName, keyBytes, pushSupport } from './pushDevice';

const linux = 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/143.0.0.0 Safari/537.36';
const iphone = 'Mozilla/5.0 (iPhone; CPU iPhone OS 26_1 like Mac OS X) AppleWebKit/605.1.15 Version/26.1 Mobile/15E148 Safari/604.1';
const able = { isSecureContext: true, navigator: { serviceWorker: {}, userAgent: linux }, PushManager: {}, Notification: { permission: 'default' } };

it('says why a browser cannot receive notifications', () => {
  expect(pushSupport(able)).toBe('ready');
  expect(pushSupport({ ...able, isSecureContext: false })).toBe('needs_https');
  expect(pushSupport({ ...able, Notification: { permission: 'denied' } })).toBe('blocked');
  expect(pushSupport({ isSecureContext: true, navigator: { userAgent: linux } })).toBe('missing');
  expect(pushSupport({ isSecureContext: true, navigator: { userAgent: iphone } })).toBe('needs_home_screen');
});

it('names a device and reads the key of the server', () => {
  expect(deviceName(linux)).toBe('Chrome on Linux');
  expect(deviceName(iphone)).toBe('Safari on iPhone');
  expect(deviceName(null)).toBe('Browser');
  expect([...keyBytes('_-8B')]).toEqual([255, 239, 1]);
});
