import { writable } from 'svelte/store';
import type { HostSamplePayload } from '#lib/backend/contract.ts';

/** Most recent metrics sample for each host, keyed by host name. */
export const samples = writable<Map<string, HostSamplePayload>>(new Map());

/**
 * Combine a metrics update with the earlier sample. For each host the core emits
 * `MetricsUpdate` in two forms: the poller's complete snapshot, and discovery's
 * partial one carrying only os-info (cpu/ram/disk left `None`). Simply replacing
 * would erase cpu/ram/disk at every connect — making the alert count flap — so every
 * field takes the new value when present and otherwise keeps the old one
 * (`new.or(existing)`).
 */
export function mergeSamples(
  prev: HostSamplePayload | undefined,
  next: HostSamplePayload
): HostSamplePayload {
  if (!prev) return next;
  return {
    cpuPercent: next.cpuPercent ?? prev.cpuPercent,
    ramPercent: next.ramPercent ?? prev.ramPercent,
    diskPercent: next.diskPercent ?? prev.diskPercent,
    uptime: next.uptime ?? prev.uptime,
    loadAvg: next.loadAvg ?? prev.loadAvg,
    osInfo: next.osInfo ?? prev.osInfo,
    // An empty list stands for "absent from this update" (the core's `None`) — keep old.
    topProcesses: next.topProcesses.length ? next.topProcesses : prev.topProcesses,
    ageSeconds: next.ageSeconds
  };
}
