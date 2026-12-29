import { describe, expect, it } from 'vitest';
import {
  MIN_PASSWORD_CHARS,
  compatNotice,
  exportRequest,
  importBlocked,
  missingSections
} from '#lib/features/preferences/backupFlow.ts';

describe('exportRequest', () => {
  it('sends no password when the backup is not protected', () => {
    expect(exportRequest(false, 'ignored', 'other')).toEqual({ ok: true, password: null });
  });

  it('refuses a password shorter than the engine accepts', () => {
    expect(
      exportRequest(true, 'a'.repeat(MIN_PASSWORD_CHARS - 1), 'a'.repeat(MIN_PASSWORD_CHARS - 1))
    ).toEqual({
      ok: false,
      error: 'short'
    });
  });

  it('counts characters, not UTF-16 units', () => {
    // Four emoji are eight UTF-16 units but only four characters.
    expect(exportRequest(true, '😀😀😀😀', '😀😀😀😀')).toEqual({ ok: false, error: 'short' });
    expect(exportRequest(true, '😀'.repeat(MIN_PASSWORD_CHARS), '😀'.repeat(MIN_PASSWORD_CHARS)).ok).toBe(
      true
    );
  });

  it('refuses a confirmation that differs', () => {
    expect(exportRequest(true, 'correct horse', 'correct hrose')).toEqual({ ok: false, error: 'mismatch' });
  });

  it('passes a good password on', () => {
    expect(exportRequest(true, 'correct horse', 'correct horse')).toEqual({
      ok: true,
      password: 'correct horse'
    });
  });
});

describe('compatNotice', () => {
  it('stays quiet for a file from this very version', () => {
    expect(compatNotice({ state: 'ready', compat: 'same' })).toBeNull();
  });

  it('warns that an older file lacks later settings', () => {
    expect(compatNotice({ state: 'ready', compat: 'older' })).toBe('backup.compatOlder');
  });

  it('advises updating first for a newer file', () => {
    expect(compatNotice({ state: 'ready', compat: 'newer' })).toBe('backup.compatNewer');
    expect(compatNotice({ state: 'passwordRequired', compat: 'newer' })).toBe('backup.compatNewer');
  });

  it('says a layout too new to read needs an update', () => {
    expect(compatNotice({ state: 'tooNew', compat: 'newer' })).toBe('backup.tooNew');
  });

  it('claims nothing about a file whose version is not stated', () => {
    expect(compatNotice({ state: 'ready', compat: 'unknown' })).toBe('backup.compatUnknown');
  });
});

describe('importBlocked', () => {
  it('blocks only a layout this build cannot read', () => {
    expect(importBlocked({ state: 'tooNew' })).toBe(true);
    expect(importBlocked({ state: 'ready' })).toBe(false);
    expect(importBlocked({ state: 'passwordRequired' })).toBe(false);
  });
});

describe('missingSections', () => {
  it('names the sections a file lacks and skips ones it does not know', () => {
    expect(missingSections(['ui', 'nothing', 'hosts'])).toEqual([
      'backup.section.ui',
      'backup.section.hosts'
    ]);
  });
});
