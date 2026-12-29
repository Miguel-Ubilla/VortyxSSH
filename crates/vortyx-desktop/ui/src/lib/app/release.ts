import { writable } from 'svelte/store';
import type { ReleaseNoticePayload } from '#lib/backend/contract.ts';

// Update offered by the banner, or null (up to date / dismissed / skipped). It is set
// by the `release-available` startup event and by a manual `probe_release` from
// Settings. Whenever it is non-null, the banner (AppShell) is rendered.
export const pendingRelease = writable<ReleaseNoticePayload | null>(null);

/** Display an available update (coming from the event or a manual check). */
export function announceRelease(info: ReleaseNoticePayload): void {
  pendingRelease.set(info);
}

/** Hide the banner for this session (nothing is persisted — it reappears next launch). */
export function hideReleaseNotice(): void {
  pendingRelease.set(null);
}
