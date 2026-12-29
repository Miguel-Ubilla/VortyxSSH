import { writable } from 'svelte/store';
import type { ProvisionStagePayload } from '#lib/backend/contract.ts';

// Progress of the automatic SSH key setup. Only one run is active at once — starting
// a new one replaces the previous. The reducers are pure, which lets the ipc router
// and the tests share a single definition; the terminal phases (complete / failed /
// rolledBack) leave the panel visible until the user closes it.

/** Phase of a run: either streaming steps, or one of the three terminal outcomes. */
export type InstallPhase =
  | { kind: 'running'; step: ProvisionStagePayload | null }
  | { kind: 'complete'; keyPath: string; passwordOff: boolean }
  | { kind: 'failed'; error: string; passwordMayBeOff: boolean }
  | { kind: 'rolledBack'; result: string };

export interface InstallRun {
  hostName: string;
  phase: InstallPhase;
}

// Currently active run, or null if no progress panel is displayed.
export const keyInstall = writable<InstallRun | null>(null);

/** Opens the panel for `hostName` in its initial running state (the step stays unknown
 *  until the first `provision-progressed` shows up — the backend is still connecting).
 *  Invoked as soon as `begin_provision` fires. */
export function startInstall(hostName: string): void {
  keyInstall.set({ hostName, phase: { kind: 'running', step: null } });
}

/** Close the panel. If the background task was mid-flight it carries on; a later
 *  terminal event reopens the panel showing its outcome (and triggers the card refresh). */
export function clearInstall(): void {
  keyInstall.set(null);
}

/** Apply a `provision-progressed` event to the active run. Only the running run of the
 *  active host advances — stray progress for a different host is ignored (single active
 *  run), and an outcome never reverts to a running panel. Pure. */
export function foldProgress(
  run: InstallRun | null,
  hostName: string,
  step: ProvisionStagePayload
): InstallRun | null {
  if (run?.hostName !== hostName || run.phase.kind !== 'running') return run;
  return { hostName, phase: { kind: 'running', step } };
}

/** A terminal outcome is always shown for its host, even when the running panel had
 *  been dismissed — so the result (and, for `complete`, the card refresh) can't be
 *  missed. Pure. */
export function foldFinished(hostName: string, keyPath: string, passwordOff: boolean): InstallRun {
  return { hostName, phase: { kind: 'complete', keyPath, passwordOff } };
}

export function foldFailed(hostName: string, error: string, passwordMayBeOff: boolean): InstallRun {
  return { hostName, phase: { kind: 'failed', error, passwordMayBeOff } };
}

export function foldRollback(hostName: string, result: string): InstallRun {
  return { hostName, phase: { kind: 'rolledBack', result } };
}

/** Key file the core creates (or reuses) for `hostName`, located where the user would
 *  find it: `vtx_<name>_ed25519` in ~/.ssh. Mirrors the core's `sanitize_hostname`:
 *  every code point outside Unicode Alphabetic / Numeric, `-` and `_` turns into `_`,
 *  the result is truncated to 64 code points, and an empty name becomes
 *  `unnamed_host`. Pure. */
export function privateKeyPath(hostName: string, windows: boolean): string {
  const kept = [...hostName].map((c) => (/^[\p{Alphabetic}\p{N}_-]$/u.test(c) ? c : '_'));
  const file = `vtx_${kept.slice(0, 64).join('') || 'unnamed_host'}_ed25519`;
  return windows ? `%USERPROFILE%\\.ssh\\${file}` : `~/.ssh/${file}`;
}
