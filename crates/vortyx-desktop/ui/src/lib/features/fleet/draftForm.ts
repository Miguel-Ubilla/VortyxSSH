// Side-effect-free host form and validation logic, kept clear of
// Svelte components so it can be unit-tested; `HostDialog.svelte` renders it. The
// validation holds the `hosts.toml` shape and its error messages in a single place.

import type {
  HostPayload,
  HostDraftPayload,
  ForwardRulePayload,
  WatchModePayload
} from '#lib/backend/contract.ts';

/** A port-forward row exactly as typed: listen on `[address:]port` locally, and reach
 *  `remoteHost:remotePort` from the host's side. */
export interface TunnelRow {
  local: string;
  remoteHost: string;
  remotePort: string;
}

/** The form fields that can be edited — all raw text (tags comma-separated, port a string). */
export interface HostFormState {
  name: string;
  hostname: string;
  user: string;
  port: string;
  identityFile: string;
  password: string;
  tags: string;
  notes: string;
  /** The card's picture as a PNG data URI; empty means the initials. */
  icon: string;
  monitoring: WatchModePayload;
  /** Port to probe; empty means "the host's SSH port". Used solely for `tcpPort`. */
  monitorPort: string;
  forwards: TunnelRow[];
  tunnelAutostart: boolean;
  forwardAgent: boolean;
}

export function blankHostForm(): HostFormState {
  // The port starts at the SSH default; the user is empty (the placeholder displays
  // `root`, the default that validation applies when it is left blank).
  return {
    name: '',
    hostname: '',
    user: '',
    port: '22',
    identityFile: '',
    password: '',
    tags: '',
    notes: '',
    icon: '',
    monitoring: 'ssh',
    monitorPort: '',
    forwards: [],
    tunnelAutostart: false,
    forwardAgent: false
  };
}

export function blankTunnelRow(): TunnelRow {
  return { local: '', remoteHost: 'localhost', remotePort: '' };
}

/** Brackets are required for an IPv6 address to withstand the colon-separated notation. */
export const wrapIpv6 = (address: string): string => (address.includes(':') ? `[${address}]` : address);

function tunnelToRow(f: ForwardRulePayload): TunnelRow {
  return {
    local: f.bindAddress == null ? String(f.bindPort) : `${wrapIpv6(f.bindAddress)}:${f.bindPort}`,
    remoteHost: f.remoteHost,
    remotePort: String(f.remotePort)
  };
}

/** Populate the edit form from a `HostPayload`. `identityFile`/`password` are left blank
 *  on purpose: the DTO leaves out both, so when editing they remain empty and mean "keep
 *  the stored value" — `upsert_host_entry` retains them unless the user types a new one. */
export function hostToForm(h: HostPayload): HostFormState {
  return {
    name: h.name,
    hostname: h.hostname,
    user: h.user,
    port: String(h.port),
    identityFile: '',
    password: '',
    tags: h.tags.join(', '),
    notes: h.notes ?? '',
    icon: h.icon ?? '',
    monitoring: h.monitoring,
    monitorPort: h.monitorPort == null ? '' : String(h.monitorPort),
    forwards: h.localForwards.map(tunnelToRow),
    tunnelAutostart: h.tunnelAutostart,
    forwardAgent: h.forwardAgent
  };
}

// Digits preceded by an optional `+`, in line with Rust's `u16::parse`; the range
// check handles 0 and overflow.
function readPort(raw: string): number | undefined {
  const v = raw.trim();
  if (!/^\+?\d+$/.test(v) || Number(v) < 1 || Number(v) > 65535) return undefined;
  return Number(v);
}

/** Reads the local side, `port` or `address:port` (IPv6 inside brackets). */
function readListenAddr(raw: string): { bindAddress?: string; bindPort: number } | string {
  const v = raw.trim();
  const bracket = /^\[([^\]]*)\]:(.*)$/.exec(v);
  const [address, portRaw] = bracket
    ? [bracket[1], bracket[2]]
    : v.includes(':')
      ? [v.slice(0, v.lastIndexOf(':')), v.slice(v.lastIndexOf(':') + 1)]
      : [undefined, v];
  if (address?.includes(':') && !bracket) return 'put an IPv6 address in brackets, e.g. [::1]:8080';
  const bindPort = readPort(portRaw);
  if (bindPort == null) return `local port must be a number between 1 and 65535, got '${portRaw.trim()}'`;
  return { bindAddress: address, bindPort };
}

/** Converts rows into forwards; empty rows are discarded, and every other row must be complete. */
function readTunnelRows(rows: TunnelRow[]): ForwardRulePayload[] | string {
  const forwards: ForwardRulePayload[] = [];
  const listening = new Map<string, number>();
  for (const [i, row] of rows.entries()) {
    if (!row.local.trim() && !row.remotePort.trim()) continue;
    const n = i + 1;
    const listen = readListenAddr(row.local);
    if (typeof listen === 'string') return `Forward ${n}: ${listen}`;
    // An IPv6 target in brackets is stored without them; the brackets only serve as notation.
    const remoteHost = row.remoteHost.trim().replace(/^\[(.*)\]$/, '$1');
    if (!remoteHost || /[\s[\]]/.test(remoteHost)) {
      return `Forward ${n}: enter the host to reach from the server, e.g. localhost`;
    }
    const remotePort = readPort(row.remotePort);
    if (remotePort == null) {
      return `Forward ${n}: remote port must be a number between 1 and 65535, got '${row.remotePort.trim()}'`;
    }
    // Two rules sharing a local port would make the entire tunnel fail when binding.
    const key = `${listen.bindAddress ?? 'localhost'}|${listen.bindPort}`;
    const clash = listening.get(key);
    if (clash) return `Forward ${n} listens on the same port as forward ${clash}`;
    listening.set(key, n);
    forwards.push({ ...listen, remoteHost, remotePort });
  }
  return forwards;
}

function splitList(raw: string): string[] {
  return raw
    .split(',')
    .map((t) => t.trim())
    .filter(Boolean);
}

export type HostFormOutcome = { ok: true; input: HostDraftPayload } | { ok: false; error: string };

/** Validates and builds a `HostDraftPayload`, or gives back an error message. Rules: name
 *  and hostname are mandatory; when empty, user defaults to `root` and port to `22`; the
 *  port has to be an integer from 1 to 65535; identity/password/notes are trimmed and
 *  turned into `undefined` when empty (keeping the wire form sparse). `proxyJump`
 *  is not exposed by the form — `upsert_host_entry`
 *  keeps any existing value through an edit. */
export function formToDraft(f: HostFormState): HostFormOutcome {
  const name = f.name.trim();
  if (!name) return { ok: false, error: 'Name cannot be empty' };
  const hostname = f.hostname.trim();
  if (!hostname) return { ok: false, error: 'Hostname / IP cannot be empty' };
  const user = f.user.trim() || 'root';

  const portRaw = f.port.trim();
  let port = 22;
  if (portRaw !== '') {
    // Digits preceded by an optional `+`, in line with Rust's `u16::parse` (which takes
    // `+22` but no `-`/decimal/hex/exponent); the range guard handles 0 and overflow.
    if (!/^\+?\d+$/.test(portRaw) || Number(portRaw) < 1 || Number(portRaw) > 65535) {
      return { ok: false, error: `Port must be a number between 1 and 65535, got '${portRaw}'` };
    }
    port = Number(portRaw);
  }

  // It matters only for a reachability host; an SSH host never has a probe port.
  let monitorPort: number | undefined;
  const monitorPortRaw = f.monitorPort.trim();
  if (f.monitoring === 'tcpPort' && monitorPortRaw !== '') {
    if (!/^\+?\d+$/.test(monitorPortRaw) || Number(monitorPortRaw) < 1 || Number(monitorPortRaw) > 65535) {
      return {
        ok: false,
        error: `Probe port must be a number between 1 and 65535, got '${monitorPortRaw}'`
      };
    }
    monitorPort = Number(monitorPortRaw);
  }

  const localForwards = readTunnelRows(f.forwards);
  if (typeof localForwards === 'string') return { ok: false, error: localForwards };

  const identityFile = f.identityFile.trim();
  const password = f.password.trim();
  const notes = f.notes.trim();
  const tags = splitList(f.tags);
  return {
    ok: true,
    input: {
      name,
      hostname,
      user,
      port,
      identityFile: identityFile || undefined,
      password: password || undefined,
      tags,
      notes: notes || undefined,
      icon: f.icon || undefined,
      monitoring: f.monitoring,
      monitorPort,
      localForwards,
      // The switch disappears along with the last row; a flag no one can see must not stay set.
      tunnelAutostart: f.tunnelAutostart && localForwards.length > 0,
      forwardAgent: f.forwardAgent
    }
  };
}
