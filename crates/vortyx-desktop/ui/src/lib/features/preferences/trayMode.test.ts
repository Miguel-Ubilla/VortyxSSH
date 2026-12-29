import { describe, expect, it } from 'vitest';
import { get } from 'svelte/store';
import {
  syncTrayWithBackend,
  readTrayMode,
  trayAvailability,
  trayMode,
  type TrayMode
} from '#lib/features/preferences/trayMode.ts';

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

describe('readBehavior', () => {
  it('reads a stored pref, and anything unexpected as off', () => {
    expect(readTrayMode({ minimizeToTray: true, closeToTray: false })).toEqual({
      minimizeToTray: true,
      closeToTray: false
    });
    for (const junk of [undefined, null, 'yes', 1, { closeToTray: 'true' }]) {
      expect(readTrayMode(junk)).toEqual({ minimizeToTray: false, closeToTray: false });
    }
  });
});

describe('driveTray', () => {
  it('hands every value to the backend and keeps what it says about the tray', async () => {
    const sent: TrayMode[] = [];
    let support = { available: true, minimize: true };
    const stop = syncTrayWithBackend(
      (b) => {
        sent.push(b);
        return Promise.resolve(support);
      },
      () => {}
    );
    // On start the current value is handed over, so a relaunch brings the behaviour back.
    await flush();
    expect(sent).toEqual([{ minimizeToTray: false, closeToTray: false }]);

    support = { available: true, minimize: false };
    trayMode.update({ closeToTray: true });
    await flush();
    expect(sent.at(-1)).toEqual({ minimizeToTray: false, closeToTray: true });
    expect(get(trayAvailability)).toEqual({ available: true, minimize: false });

    stop();
    trayMode.update({ minimizeToTray: true });
    await flush();
    expect(sent).toHaveLength(2);
  });

  it('reports a failure, and shows the tray as unavailable after one', async () => {
    trayAvailability.set({ available: true, minimize: true });
    const errors: string[] = [];
    const stop = syncTrayWithBackend(
      () => Promise.reject(new Error('Could not add the tray icon: boom')),
      (m) => errors.push(m)
    );
    await flush();
    expect(errors).toEqual(['Could not add the tray icon: boom']);
    expect(get(trayAvailability)).toEqual({ available: false, minimize: false });
    stop();
  });

  it('sends one value at a time, in the order they were set', async () => {
    const started: boolean[] = [];
    const pending: (() => void)[] = [];
    const stop = syncTrayWithBackend(
      (b) => {
        started.push(b.closeToTray);
        return new Promise((resolve) => pending.push(() => resolve({ available: true, minimize: true })));
      },
      () => {}
    );
    trayMode.update({ closeToTray: false });
    trayMode.update({ closeToTray: true });
    await flush();
    // The start value is still in flight; the two changes wait for it, and then proceed one after another.
    expect(started).toHaveLength(1);
    pending.shift()!();
    await flush();
    expect(started).toHaveLength(2);
    pending.shift()!();
    await flush();
    expect(started.slice(1)).toEqual([false, true]);
    pending.shift()!();
    stop();
  });
});
