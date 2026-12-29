// Side-effect-free derivation of card state for the dashboard grid. It is kept
// clear of Svelte components so the mapping can be unit-tested; `Dashboard.svelte`
// renders `serverCards` and handles dispatching the quick actions.

import { derived } from 'svelte/store';
import type {
  LinkStatePayload,
  HostPayload,
  ForwardRulePayload,
  HostSamplePayload,
  TopProcessPayload,
  FoundServicePayload,
  ServiceTypePayload,
  ForwardStatePayload
} from '#lib/backend/contract.ts';
import type { Health } from '#lib/ui/index.ts';
import type { TabKind } from '#lib/app/tabs.ts';
import { inventory } from '#lib/features/fleet/inventory.ts';
import { linkStates } from '#lib/features/fleet/linkStates.ts';
import { samples } from '#lib/features/fleet/samples.ts';
import { serviceMap, type DetectedServices } from '#lib/features/fleet/detected.ts';
import { tunnelStates } from '#lib/features/fleet/tunnelStates.ts';
import { shownHost, NO_REVEAL } from '#lib/shared/privacy.ts';
import type { TileSort } from '#lib/features/fleet/fleetView.ts';
import { wrapIpv6 } from '#lib/features/fleet/draftForm.ts';

// Metric severity follows the core's `metrics::threshold_level` (Ok < 60 <= Warn <=
// 85 < Crit) — the one source of truth for the colour of server state.
export function gaugeLevel(percent: number): Health {
  if (percent < 60) return 'ok';
  if (percent <= 85) return 'warn';
  return 'crit';
}

export type GaugeRow = { label: string; percent: number | null; status: Health };

export type ServiceChip = { kind: ServiceTypePayload; name: string; detail: string };

/** Whether a `tcpPort` host can be reached; `undefined` for one monitored over SSH. */
type LinkHealth = 'reachable' | 'unreachable' | 'checking';

export interface HostTile {
  host: HostPayload;
  /** Dot in the header: the health when connected, `off` when failed, otherwise neutral. */
  overall: Health;
  /** Down or never probed, with no live metrics — the card displays an offline state. */
  offline: boolean;
  /** Present only for a reachability host, which has no metrics to display. */
  reachability?: LinkHealth;
  /** Reason the latest connection attempt failed; unset unless it did. */
  failure?: string;
  metricRows: GaugeRow[];
  uptime?: string;
  osInfo?: string;
  topProcesses: TopProcessPayload[];
  detectedServices: ServiceChip[];
  servicesError?: string;
  /** Present only for a host that has port forwards. */
  tunnel?: TunnelBadge;
}

export interface TunnelBadge {
  forwards: ForwardRulePayload[];
  /** Connecting, up or retrying — the state a Stop button halts. */
  running: boolean;
  dot: Health;
  label: string;
  /** Reason the latest attempt failed, whether it is retrying or has given up. */
  message?: string;
  autostart: boolean;
}

/** A host's tunnel in the form its card presents; `undefined` if it has no forwards. */
export function buildTunnelBadge(
  host: HostPayload,
  status: ForwardStatePayload | undefined
): TunnelBadge | undefined {
  if (host.localForwards.length === 0) return undefined;
  const base = { forwards: host.localForwards, autostart: host.tunnelAutostart };
  switch (status?.kind) {
    case 'connecting':
      return { ...base, running: true, dot: 'unknown', label: 'Connecting…' };
    case 'up':
      return { ...base, running: true, dot: 'ok', label: 'Active' };
    case 'retrying':
      return { ...base, running: true, dot: 'warn', label: 'Reconnecting…', message: status.message };
    case 'failed':
      return { ...base, running: false, dot: 'off', label: 'Failed', message: status.message };
    default:
      return { ...base, running: false, dot: 'unknown', label: 'Off' };
  }
}

/** An address as displayed by a forward: masked in streamer mode, like any host address. */
function disguisedOrPlain(address: string, streamerOn: boolean): string {
  return NO_REVEAL.test(address) ? address : shownHost(address, streamerOn);
}

/** The place a forward listens on: `localhost` unless the rule gives an address, `*` for all. */
export function tunnelListenLabel(f: ForwardRulePayload, streamerOn: boolean): string {
  const bind = f.bindAddress == null ? 'localhost' : f.bindAddress === '' ? '*' : f.bindAddress;
  return `${wrapIpv6(disguisedOrPlain(bind, streamerOn))}:${f.bindPort}`;
}

/** The destination a forward leads to, resolved on the server. */
export function tunnelTargetLabel(f: ForwardRulePayload, streamerOn: boolean): string {
  return `${wrapIpv6(disguisedOrPlain(f.remoteHost, streamerOn))}:${f.remotePort}`;
}

const LEVEL_ORDER: Health[] = ['ok', 'warn', 'crit'];

const SERVICE_LABELS: Record<ServiceTypePayload, string> = {
  docker: 'Docker',
  nginx: 'Nginx',
  postgresql: 'PostgreSQL',
  redis: 'Redis',
  nodejs: 'Node.js'
};

function buildGaugeRow(label: string, value: number | null | undefined): GaugeRow {
  const percent = value ?? null;
  return { label, percent, status: percent == null ? 'unknown' : gaugeLevel(percent) };
}

/** The highest severity among the metrics that gave a value; `ok` if none did. */
function worstLevel(rows: GaugeRow[]): Health {
  let worst: Health = 'ok';
  for (const row of rows) {
    if (row.percent == null) continue;
    if (LEVEL_ORDER.indexOf(row.status) > LEVEL_ORDER.indexOf(worst)) worst = row.status;
  }
  return worst;
}

function gaugeText(service: FoundServicePayload, name: string): number | undefined {
  return service.metrics.find((m) => m.name === name)?.value;
}

// Only Docker container counts come with the discovery quick-scan (see the core's
// `docker::quick_metrics`); the remaining kinds have no quick metrics, so their
// chip displays the service name alone. An empty detail means name only.
function serviceSummary(service: FoundServicePayload): string {
  if (service.kind !== 'docker') return '';
  const total = gaugeText(service, 'containers_total');
  if (total == null) return '';
  if (total === 0) return 'no containers';
  const running = gaugeText(service, 'containers_running') ?? 0;
  return `${running}/${total} running`;
}

/** Construct a card's view state out of a host and its live status/metrics/services. */
export function buildTile(
  host: HostPayload,
  status: LinkStatePayload | undefined,
  m: HostSamplePayload | undefined,
  svc: DetectedServices | undefined,
  tunnel?: ForwardStatePayload
): HostTile {
  // A reachability host is probed through a TCP connect and never reports metrics, so
  // gauges would be fiction — the card presents the probe result in their place.
  if (host.monitoring !== 'ssh') {
    const kind = status?.kind;
    return {
      host,
      overall: kind === 'connected' ? 'ok' : kind === 'failed' ? 'off' : 'unknown',
      offline: kind === 'failed',
      reachability: kind === 'connected' ? 'reachable' : kind === 'failed' ? 'unreachable' : 'checking',
      failure: failureReason(status),
      metricRows: [],
      topProcesses: [],
      detectedServices: [],
      tunnel: buildTunnelBadge(host, tunnel)
    };
  }

  const metricRows: GaugeRow[] = [
    buildGaugeRow('CPU', m?.cpuPercent),
    buildGaugeRow('RAM', m?.ramPercent),
    buildGaugeRow('Disk', m?.diskPercent)
  ];
  const kind = status?.kind;
  const connected = kind === 'connected';
  const overall: Health = connected ? worstLevel(metricRows) : kind === 'failed' ? 'off' : 'unknown';
  // Offline rule: a host that is down or unprobed and has
  // no metrics sample whatsoever counts as offline; any sample — even one with only
  // os-info from discovery — is still rendered. Connecting remains live.
  const offline = (kind === undefined || kind === 'unknown' || kind === 'failed') && m === undefined;

  const detectedServices: ServiceChip[] =
    svc?.kind === 'detected'
      ? svc.services.map((s) => ({ kind: s.kind, name: SERVICE_LABELS[s.kind], detail: serviceSummary(s) }))
      : [];

  return {
    host,
    overall,
    offline,
    failure: failureReason(status),
    metricRows,
    uptime: m?.uptime ?? undefined,
    osInfo: m?.osInfo ?? undefined,
    topProcesses: m?.topProcesses ?? [],
    detectedServices,
    servicesError: svc?.kind === 'failed' ? svc.message : undefined,
    tunnel: buildTunnelBadge(host, tunnel)
  };
}

function failureReason(status: LinkStatePayload | undefined): string | undefined {
  return status?.kind === 'failed' ? status.message : undefined;
}

/** Live dashboard cards, one for each host, recalculated whenever any live store changes. */
export const hostTiles = derived(
  [inventory, linkStates, samples, serviceMap, tunnelStates],
  ([$hosts, $statuses, $metrics, $services, $tunnels]) =>
    $hosts.map((host) =>
      buildTile(
        host,
        $statuses.get(host.name),
        $metrics.get(host.name),
        $services.get(host.name),
        $tunnels.get(host.name)
      )
    )
);

// Substring filter, ignoring case, applied to a card's name / hostname / tags / notes.
// With an empty query every card is kept.
export function matchHosts(cards: HostTile[], query: string): HostTile[] {
  const q = query.trim().toLowerCase();
  if (!q) return cards;
  return cards.filter(
    ({ host }) =>
      host.name.toLowerCase().includes(q) ||
      host.hostname.toLowerCase().includes(q) ||
      host.tags.some((t) => t.toLowerCase().includes(q)) ||
      (host.notes?.toLowerCase().includes(q) ?? false)
  );
}

/** The status segments in the dashboard toolbar. They split the hosts just as the
 *  status strip counts them (`computeFleetSummary`): online, alert, and everything else. */
export type StatusFilter = 'all' | 'online' | 'alert' | 'offline';

export function matchStatus(cards: HostTile[], filter: StatusFilter): HostTile[] {
  if (filter === 'all') return cards;
  const bucket = (c: HostTile): Exclude<StatusFilter, 'all'> =>
    c.overall === 'ok' ? 'online' : c.overall === 'warn' || c.overall === 'crit' ? 'alert' : 'offline';
  return cards.filter((c) => bucket(c) === filter);
}

/** A steady palette slot (1–6) for a host, so that its icon tile retains its colour. */
export function tileHue(name: string): 1 | 2 | 3 | 4 | 5 | 6 {
  let h = 0;
  for (const ch of name) h = (h * 31 + ch.codePointAt(0)!) >>> 0;
  return ((h % 6) + 1) as 1 | 2 | 3 | 4 | 5 | 6;
}

/** One or two letters for the icon tile: the initials from the first two words of the name. */
export function tileInitials(name: string): string {
  const words = name.split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  const letters = words.length > 1 ? words[0][0] + words[1][0] : (words[0] ?? name).slice(0, 2);
  return letters.toUpperCase();
}

// Status sort based on card state: connected at the start, failed at the end. The card
// cannot distinguish connecting from not yet probed, so both share the middle, in config order.
function healthRank(card: HostTile): number {
  if (card.overall === 'off') return 2;
  return card.overall === 'unknown' ? 1 : 0;
}

const nameSortKey = (h: HostPayload): string => JSON.stringify([h.name]);
const addressSortKey = (h: HostPayload): string => JSON.stringify([h.name, h.user, h.hostname, h.port]);

/** The way the custom order refers to a host. Build it from all hosts rather than a
 *  filtered few: a name repeated in a hand-edited hosts.toml or ~/.ssh/config gets
 *  user@hostname:port appended, and a later entry at the same address gets its count as
 *  well, which stays valid as long as config order does. The count is looked up by
 *  object, so key the hosts it was built from. Thus a unique host keeps its position when
 *  its address is edited; JSON prevents the parts from merging into each other. */
export function orderTileKeys(hosts: readonly HostPayload[]): (host: HostPayload) => string {
  const seen = new Set<string>();
  const repeated = new Set<string>();
  for (const { name } of hosts) (seen.has(name) ? repeated : seen).add(name);
  const keyOf = (h: HostPayload): string => (repeated.has(h.name) ? addressSortKey(h) : nameSortKey(h));
  const copies = new Map<string, number>();
  const later = new Map<HostPayload, string>();
  for (const h of hosts) {
    const key = keyOf(h);
    const n = copies.get(key) ?? 0;
    copies.set(key, n + 1);
    if (n) later.set(h, JSON.stringify([h.name, h.user, h.hostname, h.port, n]));
  }
  return (h) => later.get(h) ?? keyOf(h);
}

// The locale is fixed: the system one may be POSIX (C.UTF-8), whose collation places
// every capital ahead of any lowercase letter, regardless of sensitivity.
const compareByName = new Intl.Collator('en', { numeric: true, sensitivity: 'base' });

/** Cards arranged in dashboard order. `order` is the custom order by `keyOf` (`orderKeys`);
 *  hosts missing from it come after, in config order. The sort is stable, so ties retain
 *  config order. */
export function sortTiles(
  cards: HostTile[],
  sort: TileSort,
  order: readonly string[],
  keyOf: (host: HostPayload) => string
): HostTile[] {
  const sorted = [...cards];
  if (sort === 'name') return sorted.sort((a, b) => compareByName.compare(a.host.name, b.host.name));
  if (sort === 'status') return sorted.sort((a, b) => healthRank(a) - healthRank(b));
  const rank = new Map(order.map((key, i) => [key, i]));
  // When a namesake appears or disappears a host's key changes; its other forms hold its place.
  const at = ({ host: h }: HostTile): number =>
    rank.get(keyOf(h)) ?? rank.get(addressSortKey(h)) ?? rank.get(nameSortKey(h)) ?? order.length;
  return sorted.sort((a, b) => at(a) - at(b));
}

/** The custom order once `run[from]` is moved to index `to` of `run`, a run of cards
 *  displayed on screen (a section, or the entire grid). `all` is every card in screen
 *  order; cards outside the run stay where they are. */
export function moveTile(
  all: HostTile[],
  run: HostTile[],
  from: number,
  to: number,
  keyOf: (host: HostPayload) => string
): string[] {
  const moved = keyOf(run[from].host);
  const rest = run.filter((_, i) => i !== from).map((c) => keyOf(c.host));
  // Use a neighbour within the run as the anchor.
  const next: string | undefined = rest[to];
  const prev = to > 0 ? rest[to - 1] : undefined;
  const order = all.map((c) => keyOf(c.host)).filter((k) => k !== moved);
  const at =
    next !== undefined ? order.indexOf(next) : prev !== undefined ? order.indexOf(prev) + 1 : order.length;
  order.splice(at, 0, moved);
  return order;
}

const compareTagGroups = (a: string, b: string): number => {
  const la = a.toLowerCase();
  const lb = b.toLowerCase();
  if (la !== lb) return la < lb ? -1 : 1;
  return a < b ? -1 : a > b ? 1 : 0;
};

/** A single dashboard section; `tag` is `null` for the "Untagged" section. */
type TileGroup = { tag: string | null; cards: HostTile[] };

// Group-by-tag: a card is placed under its first non-blank tag, so it appears
// only once. Sections are sorted ignoring case, with "Untagged" at the end; within a
// section the input order is preserved.
export function bucketByTag(cards: HostTile[]): TileGroup[] {
  const sections = new Map<string | null, HostTile[]>();
  for (const card of cards) {
    const tag = card.host.tags.map((t) => t.trim()).find((t) => t !== '') ?? null;
    const section = sections.get(tag);
    if (section) section.push(card);
    else sections.set(tag, [card]);
  }
  return [...sections]
    .map(([tag, cards]) => ({ tag, cards }))
    .sort((a, b) => (a.tag === null ? 1 : b.tag === null ? -1 : compareTagGroups(a.tag, b.tag)));
}

// Host-first quick actions: `sh` opens a terminal and `files` opens
// SFTP — both through the shared spawn path. The kind also works as an icon name.
export type TileAction = { id: 'sh' | 'files'; label: string; kind: TabKind };

export const TILE_ACTIONS: readonly TileAction[] = [
  { id: 'sh', label: 'sh', kind: 'terminal' },
  { id: 'files', label: 'files', kind: 'sftp' }
];
