import { afterEach, describe, expect, it, vi } from 'vitest';
import { get } from 'svelte/store';
import { faultBanner, FAULT_TTL_MS } from '#lib/app/faults.ts';

describe('lastError — auto-clearing status-bar error', () => {
  afterEach(() => {
    faultBanner.set(null);
    vi.useRealTimers();
  });

  it('clears itself after the TTL so the bar does not pin a resolved error', () => {
    vi.useFakeTimers();
    faultBanner.set('permission denied');
    expect(get(faultBanner)).toBe('permission denied');
    vi.advanceTimersByTime(FAULT_TTL_MS - 1);
    expect(get(faultBanner)).toBe('permission denied');
    vi.advanceTimersByTime(1);
    expect(get(faultBanner)).toBeNull();
  });

  it('a fresh error restarts the window instead of inheriting the old deadline', () => {
    vi.useFakeTimers();
    faultBanner.set('first');
    vi.advanceTimersByTime(FAULT_TTL_MS - 100);
    faultBanner.set('second');
    // The previous deadline would have fired here; the new one has not.
    vi.advanceTimersByTime(200);
    expect(get(faultBanner)).toBe('second');
    vi.advanceTimersByTime(FAULT_TTL_MS);
    expect(get(faultBanner)).toBeNull();
  });

  it('set(null) clears immediately and cancels the pending timer', () => {
    vi.useFakeTimers();
    faultBanner.set('boom');
    faultBanner.set(null);
    expect(get(faultBanner)).toBeNull();
    // No leftover timer brings a cleared error back.
    vi.advanceTimersByTime(FAULT_TTL_MS * 2);
    expect(get(faultBanner)).toBeNull();
  });
});
