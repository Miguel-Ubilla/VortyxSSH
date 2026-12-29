import { beforeEach, describe, expect, it, vi } from 'vitest';

const backend = { get: vi.fn(), set: vi.fn(), save: vi.fn() };
vi.mock('@tauri-apps/plugin-store', () => ({ load: vi.fn(async () => backend) }));

import { applyUiPrefs, collectUiPrefs, pickUiPrefs } from '#lib/features/preferences/backupUi.ts';

beforeEach(() => {
  backend.get.mockReset().mockResolvedValue(undefined);
  backend.set.mockReset().mockResolvedValue(undefined);
  backend.save.mockReset().mockResolvedValue(undefined);
});

describe('pickUiPrefs', () => {
  it('keeps the known preferences and drops everything else', () => {
    const text = JSON.stringify({ theme: 'light', evil: 'x', refreshInterval: 60 });
    expect(pickUiPrefs(text)).toEqual({ theme: 'light', refreshInterval: 60 });
  });

  it('survives text that is missing, broken or not an object', () => {
    expect(pickUiPrefs(null)).toEqual({});
    expect(pickUiPrefs('{nope')).toEqual({});
    expect(pickUiPrefs('[1,2]')).toEqual({});
    expect(pickUiPrefs('"theme"')).toEqual({});
  });
});

describe('collectUiPrefs', () => {
  it('gathers only the preferences that are set', async () => {
    backend.get.mockImplementation(async (key: string) => (key === 'theme' ? 'light' : undefined));
    expect(JSON.parse((await collectUiPrefs()) ?? 'null')).toEqual({ theme: 'light' });
  });

  it('gives null when nothing is stored', async () => {
    expect(await collectUiPrefs()).toBeNull();
  });
});

describe('applyUiPrefs', () => {
  it('writes the known keys to the store and saves', async () => {
    const n = await applyUiPrefs(JSON.stringify({ theme: 'dark', other: 1 }));
    expect(n).toBe(1);
    expect(backend.set).toHaveBeenCalledWith('theme', 'dark');
    expect(backend.set).not.toHaveBeenCalledWith('other', 1);
    expect(backend.save).toHaveBeenCalled();
  });

  it('does nothing for a backup without interface preferences', async () => {
    expect(await applyUiPrefs(null)).toBe(0);
    expect(backend.save).not.toHaveBeenCalled();
  });
});
