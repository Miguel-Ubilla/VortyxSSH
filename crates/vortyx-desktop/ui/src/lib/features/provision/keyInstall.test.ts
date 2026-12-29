import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';
import type { ProvisionStagePayload } from '#lib/backend/contract.ts';
import {
  startInstall,
  clearInstall,
  privateKeyPath,
  keyInstall,
  foldFinished,
  foldFailed,
  foldProgress,
  foldRollback,
  type InstallRun
} from '#lib/features/provision/keyInstall.ts';

function step(index: number, description = 'Working'): ProvisionStagePayload {
  return { index, total: 6, description };
}

describe('key-setup run lifecycle', () => {
  beforeEach(() => clearInstall());

  it('beginKeySetup opens a running panel with no step yet', () => {
    startInstall('web-1');
    expect(get(keyInstall)).toEqual({ hostName: 'web-1', phase: { kind: 'running', step: null } });
  });

  it('dismiss clears the panel', () => {
    startInstall('web-1');
    clearInstall();
    expect(get(keyInstall)).toBeNull();
  });
});

describe('reduceProgress', () => {
  const running: InstallRun = { hostName: 'web-1', phase: { kind: 'running', step: null } };

  it('advances the active host run to the reported step', () => {
    const s = step(3, 'Verifying key authentication');
    expect(foldProgress(running, 'web-1', s)).toEqual({
      hostName: 'web-1',
      phase: { kind: 'running', step: s }
    });
  });

  it('ignores progress for a different host (single active run)', () => {
    // A step that belongs to a different host must not take over the active panel.
    expect(foldProgress(running, 'db-9', step(2))).toBe(running);
  });

  it('ignores progress when no run is active', () => {
    expect(foldProgress(null, 'web-1', step(1))).toBeNull();
  });

  it('never turns an outcome back into a running panel', () => {
    const done: InstallRun = {
      hostName: 'web-1',
      phase: { kind: 'complete', keyPath: '/k', passwordOff: true }
    };
    const failed: InstallRun = {
      hostName: 'web-1',
      phase: { kind: 'failed', error: 'x', passwordMayBeOff: true }
    };
    // A step arriving late must not conceal the outcome, and especially not a may-be-off failure.
    expect(foldProgress(done, 'web-1', step(4))).toBe(done);
    expect(foldProgress(failed, 'web-1', step(5))).toBe(failed);
    expect(foldProgress(done, 'db-9', step(4))).toBe(done);
  });
});

describe('terminal reducers', () => {
  it('reduceComplete carries the key path and whether password login is off', () => {
    expect(foldFinished('web-1', '/home/me/.ssh/vtx_web-1_ed25519', false)).toEqual({
      hostName: 'web-1',
      phase: { kind: 'complete', keyPath: '/home/me/.ssh/vtx_web-1_ed25519', passwordOff: false }
    });
  });

  it('reduceFailed carries the error and whether password login may be off', () => {
    expect(foldFailed('web-1', 'Connection failed', true)).toEqual({
      hostName: 'web-1',
      phase: { kind: 'failed', error: 'Connection failed', passwordMayBeOff: true }
    });
  });

  it('reduceRollback carries the rollback result', () => {
    expect(foldRollback('web-1', 'Restored password auth.')).toEqual({
      hostName: 'web-1',
      phase: { kind: 'rolledBack', result: 'Restored password auth.' }
    });
  });
});

describe('keyFilePath', () => {
  // Locked to what the core's `sanitize_hostname` yields for the same inputs.
  it.each([
    ['web-prod_1', 'web-prod_1'],
    ['web.1', 'web_1'],
    ['Ελλάδα.prod-1', 'Ελλάδα_prod-1'],
    ['日本語', '日本語'],
    ['db²½Ⅻ', 'db²½Ⅻ'],
    ['my server (prod)', 'my_server__prod_'],
    ['../../etc/passwd', '______etc_passwd'],
    ['😀db', '_db'],
    ['e\u0301x', 'e_x'],
    ['', 'unnamed_host']
  ])('sanitizes %j to %s', (name, sanitized) => {
    expect(privateKeyPath(name, false)).toBe(`~/.ssh/vtx_${sanitized}_ed25519`);
  });

  it('cuts the name to 64 code points', () => {
    expect(privateKeyPath('λ'.repeat(70), false)).toBe(`~/.ssh/vtx_${'λ'.repeat(64)}_ed25519`);
  });

  it('shows the Windows profile folder on Windows', () => {
    expect(privateKeyPath('web.1', true)).toBe('%USERPROFILE%\\.ssh\\vtx_web_1_ed25519');
  });
});
