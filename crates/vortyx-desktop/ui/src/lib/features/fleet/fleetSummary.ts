// Status-bar summary computed on the frontend. No wire DTO goes across the
// boundary — the counts are taken from `hosts` + `statuses` + `metrics`.

import { derived } from 'svelte/store';
import type { LinkStatePayload, HostPayload, HostSamplePayload } from '#lib/backend/contract.ts';
import { inventory } from '#lib/features/fleet/inventory.ts';
import { linkStates } from '#lib/features/fleet/linkStates.ts';
import { samples } from '#lib/features/fleet/samples.ts';

export type FleetSummary = { total: number; online: number; alert: number; offline: number };

// A metric reaching or exceeding this percentage is "over its threshold" — the limit
// of `metrics::threshold_level` (Ok < 60), which is the one source of truth in the core.
const BREACH_PERCENT = 60;

/** A connected host is in alert if any one of cpu/ram/disk is above its threshold. */
function exceedsLimit(m: HostSamplePayload | undefined): boolean {
  if (!m) return false;
  return [m.cpuPercent, m.ramPercent, m.diskPercent].some((v) => v != null && v >= BREACH_PERCENT);
}

/**
 * Put every host into exactly one of online / alert / offline, so that the three
 * counts split the host list and always add up to `total`:
 * - `online`  — connected, with no problem.
 * - `alert`   — connected, yet a metric is above its threshold.
 * - `offline` — everything not connected: failed, and also not-yet-probed
 *   (unknown) and connecting, which are not up and therefore count as offline.
 */
export function computeFleetSummary(
  hostList: HostPayload[],
  statusMap: Map<string, LinkStatePayload>,
  metricMap: Map<string, HostSamplePayload>
): FleetSummary {
  let online = 0;
  let alert = 0;
  let offline = 0;
  for (const host of hostList) {
    if (statusMap.get(host.name)?.kind === 'connected') {
      // A reachability host never refreshes its metrics; a sample remaining from
      // before the switch would keep it stuck in `alert` until the app restarts.
      const sample = host.monitoring === 'ssh' ? metricMap.get(host.name) : undefined;
      if (exceedsLimit(sample)) alert++;
      else online++;
    } else {
      offline++;
    }
  }
  return { total: hostList.length, online, alert, offline };
}

/** Live status-bar summary; it is recalculated whenever hosts, statuses and metrics change. */
export const fleetSummary = derived([inventory, linkStates, samples], ([$hosts, $statuses, $metrics]) =>
  computeFleetSummary($hosts, $statuses, $metrics)
);
