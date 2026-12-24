import { useCallback, useEffect, useState, type ReactElement } from 'react';
import type { PushDevice, PushPreferences } from '../../../../shared/push';
import { api } from '../apiClient';
import { deviceName, PUSH_HELP, pushSupport, subscribeDevice, thisDevice } from '../pushDevice';
import { Surface, SurfaceRow } from './Surface';

const EVENTS: Array<[keyof PushPreferences, string]> = [
  ['needsDecision', 'Something waits for you'],
  ['runFinished', 'A run finished'],
  ['runFailed', 'A run failed'],
  ['routineLimit', 'A routine reached its daily limit'],
];

const why = (error: unknown): string => (error instanceof Error ? error.message : 'It did not work. Try again.');

/** Notifications that arrive while Kepler is closed, device by device. */
export function PushNotifications({ onToast }: { onToast: (message: string) => void }): ReactElement {
  const [devices, setDevices] = useState<PushDevice[]>([]);
  const [preferences, setPreferences] = useState<PushPreferences | null>(null);
  const [here, setHere] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const support = pushSupport(window);

  const load = useCallback(async () => {
    const [list, chosen, mine] = await Promise.all([api.pushDevices(), api.pushPreferences(), support === 'ready' ? thisDevice() : null]);
    setDevices(list.subscriptions);
    setPreferences(chosen.preferences);
    setHere(mine?.endpoint ?? null);
  }, [support]);

  const act = async (work: () => Promise<string | null>): Promise<void> => {
    setBusy(true);
    try {
      const said = await work();
      await load();
      if (said) onToast(said);
    } catch (error) {
      onToast(why(error));
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    load().catch((error: unknown) => onToast(why(error)));
  }, [load, onToast]);

  const turnOn = () =>
    act(async () => {
      const subscription = await subscribeDevice((await api.pushConfig()).publicKey);
      if (!subscription) return 'The browser was told not to show them.';
      await api.addPushDevice({ ...subscription.toJSON(), userAgent: navigator.userAgent });
      return 'Notifications are on for this device.';
    });
  const remove = (device: PushDevice) =>
    act(async () => {
      await api.removePushDevice(device.id);
      if (device.endpoint === here) await (await thisDevice())?.unsubscribe();
      return `${deviceName(device.userAgent)} gets no more notifications.`;
    });
  const test = () =>
    act(async () => {
      const { sent, failed } = await api.testPush();
      return sent > 0 ? 'Sent. It arrives in a few seconds.' : failed > 0 ? 'The push service refused it. Remove the device and turn it on again.' : 'No device to send it to.';
    });

  const on = devices.some((device) => device.endpoint === here);
  return (
    <Surface
      title="Notifications"
      note={support === 'ready' ? 'They arrive also when Kepler is closed. They carry a title, never what is in your projects.' : PUSH_HELP[support]}
      side={support === 'ready' && !on && (
        <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" disabled={busy} onClick={() => void turnOn()}>Turn on here</button>
      )}
    >
      {devices.length > 0 && (
        <ul className="kp-sf-rows">
          {devices.map((device) => (
            <SurfaceRow key={device.id} title={deviceName(device.userAgent)} note={device.endpoint === here ? 'This device' : `Since ${new Date(device.createdAt).toLocaleDateString()}`}>
              {device.endpoint === here && <button type="button" className="cc-btn cc-btn-sm" disabled={busy} onClick={() => void test()}>Send a test</button>}
              <button type="button" className="cc-btn cc-btn-sm" disabled={busy} aria-label={`Turn off on ${deviceName(device.userAgent)}`} onClick={() => void remove(device)}>Turn off</button>
            </SurfaceRow>
          ))}
          {preferences && EVENTS.map(([event, label]) => (
            <SurfaceRow key={event} title={label}>
              <input
                type="checkbox"
                aria-label={label}
                checked={preferences[event]}
                disabled={busy}
                onChange={(change) => {
                  const next = change.target.checked;
                  void act(async () => {
                    await api.choosePush({ [event]: next });
                    return null;
                  });
                }}
              />
            </SurfaceRow>
          ))}
        </ul>
      )}
    </Surface>
  );
}
