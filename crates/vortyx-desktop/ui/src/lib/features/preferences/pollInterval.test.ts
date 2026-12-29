import { beforeEach, describe, expect, it, vi } from 'vitest';
import { sanitizeSeconds, runPollLoop, pollInterval } from '#lib/features/preferences/pollInterval.ts';

describe('clampInterval', () => {
  it('accepts positive numbers and rounds them', () => {
    expect(sanitizeSeconds(30)).toBe(30);
    expect(sanitizeSeconds('60')).toBe(60);
    expect(sanitizeSeconds(12.7)).toBe(13);
  });

  it('falls back to the default for junk or non-positive values', () => {
    expect(sanitizeSeconds('abc')).toBe(30);
    expect(sanitizeSeconds(0)).toBe(30);
    expect(sanitizeSeconds(-5)).toBe(30);
    expect(sanitizeSeconds(Number.NaN)).toBe(30);
  });
});

describe('driveMetricsRefresh', () => {
  beforeEach(() => pollInterval.set(30));

  it('arms on the current interval, re-arms when it changes, and disposes cleanly', () => {
    const refresh = vi.fn();
    let nextId = 1;
    const cleared: number[] = [];
    const armed: Array<{ ms: number; id: number }> = [];
    const fakeSet = ((_fn: () => void, ms?: number) => {
      const id = nextId++;
      armed.push({ ms: ms ?? 0, id });
      return id;
    }) as unknown as typeof setInterval;
    const fakeClear = ((id?: number) => {
      if (id !== undefined) cleared.push(id);
    }) as unknown as typeof clearInterval;

    pollInterval.set(30);
    const stop = runPollLoop(refresh, fakeSet, fakeClear);
    // Subscribing starts the timer right away using the current interval.
    expect(armed.at(-1)?.ms).toBe(30_000);
    const firstTimer = armed.at(-1)!.id;

    // When the interval changes, the old timer is cleared and a new one is armed with the new value.
    pollInterval.set(10);
    expect(cleared).toContain(firstTimer);
    expect(armed.at(-1)?.ms).toBe(10_000);

    // Disposing removes the active timer.
    const lastTimer = armed.at(-1)!.id;
    stop();
    expect(cleared).toContain(lastTimer);
  });

  it('invokes the provided refresh callback as the timer body', () => {
    const refresh = vi.fn();
    let body: (() => void) | undefined;
    const fakeSet = ((fn: () => void) => {
      body = fn;
      return 1;
    }) as unknown as typeof setInterval;
    const fakeClear = (() => {}) as unknown as typeof clearInterval;

    const stop = runPollLoop(refresh, fakeSet, fakeClear);
    body?.();
    expect(refresh).toHaveBeenCalledTimes(1);
    stop();
  });
});
