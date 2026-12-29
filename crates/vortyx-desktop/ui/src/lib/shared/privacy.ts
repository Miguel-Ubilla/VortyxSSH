import { derived, writable } from 'svelte/store';
import type { HostPayload } from '#lib/backend/contract.ts';
import { inventory } from '#lib/features/fleet/inventory.ts';

// Streamer mode: a privacy preference that replaces real host addresses in the UI with
// deterministic, realistic-looking fake ones, so IPs are never visible on screen while
// recording. It only transforms what is displayed — every connection still uses the
// real address. The preference is stored like the other UI-chrome prefs
// (tauri-plugin-store + a localStorage mirror for first paint), the same shape as the
// sidebar-collapse one.
const STORAGE_KEY = 'vtx-streamer-mode';
const PREFS_FILE = 'settings.json';
const PREFS_ENTRY = 'streamerMode';

function readLocalCopy(): boolean {
  try {
    return localStorage.getItem(STORAGE_KEY) === 'true';
  } catch {
    return false; // No localStorage: fall back to off.
  }
}

function writeLocalCopy(on: boolean): void {
  try {
    localStorage.setItem(STORAGE_KEY, String(on));
  } catch {
    // No localStorage (hardened webview): the store's copy is the canonical one.
  }
}

async function writePrefsEntry(on: boolean): Promise<void> {
  try {
    const { load } = await import('@tauri-apps/plugin-store');
    const store = await load(PREFS_FILE);
    await store.set(PREFS_ENTRY, on);
    await store.save();
  } catch {
    // Outside Tauri (tests, vite preview): the localStorage mirror is enough.
  }
}

function createPrivacyMode() {
  const initial = readLocalCopy();
  const { subscribe, set: setStore } = writable<boolean>(initial);
  let current = initial;
  let interacted = false;

  function apply(on: boolean, user: boolean): void {
    current = on;
    setStore(on);
    writeLocalCopy(on);
    if (user) {
      interacted = true;
      void writePrefsEntry(on);
    }
  }

  return {
    subscribe,
    set: (on: boolean) => apply(on, true),
    toggle: () => apply(!current, true),
    /** Sync with the canonical tauri-plugin-store value as soon as Tauri can be reached. */
    async hydrate(): Promise<void> {
      try {
        const { load } = await import('@tauri-apps/plugin-store');
        const store = await load(PREFS_FILE);
        const saved = await store.get<boolean>(PREFS_ENTRY);
        if (!interacted && typeof saved === 'boolean') apply(saved, false);
      } catch {
        // Can't reach the store: stay with the mirrored value.
      }
    }
  };
}

export const privacyMode = createPrivacyMode();

// --- Deterministic, pure address masking ----------------------------------------

// 32-bit FNV-1a-style hash (using Math.imul), so that a given host always yields the
// same disguised address throughout the session — consistent across cards, the palette,
// and refreshes. It is salted, which gives each octet/segment its own independent value.
function fnvHash(seed: string, salt: number): number {
  let h = (0x811c9dc5 ^ salt) >>> 0;
  for (let i = 0; i < seed.length; i++) {
    h ^= seed.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

// Leading octets that look like genuine public space, so a disguise never seems private/local.
const PUBLIC_OCTETS = [
  23, 45, 51, 62, 72, 84, 91, 103, 116, 128, 139, 146, 151, 167, 178, 185, 193, 201, 209, 217
];

// Made-up words for disguised domains; a hostname label that looks real.
const FAKE_DOMAIN_WORDS = [
  'amber',
  'basalt',
  'canyon',
  'drift',
  'ember',
  'fjord',
  'glacier',
  'horizon',
  'indigo',
  'jasper',
  'keel',
  'lantern',
  'meadow',
  'nexus',
  'obsidian',
  'solstice'
];

function looksLikeIpv4(host: string): boolean {
  const parts = host.split('.');
  return parts.length === 4 && parts.every((p) => /^\d{1,3}$/.test(p) && Number(p) <= 255);
}

function disguiseIpv4(host: string): string {
  const first = PUBLIC_OCTETS[fnvHash(host, 1) % PUBLIC_OCTETS.length];
  const b = fnvHash(host, 2) % 256;
  const c = fnvHash(host, 3) % 256;
  const d = 1 + (fnvHash(host, 4) % 254); // 1..254 — .0 and .255 are skipped
  return `${first}.${b}.${c}.${d}`;
}

function disguiseIpv6(host: string): string {
  const g = (salt: number): string => (fnvHash(host, salt) & 0xffff).toString(16).padStart(4, '0');
  return `2a02:${g(1)}:${g(2)}::${g(3)}`;
}

function disguiseDomain(host: string): string {
  const labels = host.split('.');
  const tld = labels.length > 1 ? labels[labels.length - 1] : 'net';
  const word = FAKE_DOMAIN_WORDS[fnvHash(host, 5) % FAKE_DOMAIN_WORDS.length];
  const n = fnvHash(host, 6) % 100;
  return `${word}${n}.${tld}`;
}

/** Disguised address for `hostname`, with the same shape as the original (IPv4 → IPv4,
 *  IPv6 → IPv6, domain → domain with the same TLD) and stable for a given input. */
export function disguiseHost(hostname: string): string {
  const h = hostname.trim();
  if (!h) return hostname;
  if (looksLikeIpv4(h)) return disguiseIpv4(h);
  if (h.includes(':')) return disguiseIpv6(h);
  return disguiseDomain(h);
}

/** Address to show for a host: the disguised one with streamer mode on, otherwise the real one. */
export function shownHost(hostname: string, streamerOn: boolean): string {
  return streamerOn ? disguiseHost(hostname) : hostname;
}

// Loopback and wildcard addresses give nothing away, and look wrong when disguised.
export const NO_REVEAL = /^(localhost|127(\.\d{1,3}){3}|::1|\*|0\.0\.0\.0|::)$/i;

/** `address` disguised the way a host address is, except when it gives nothing away. */
export function disguiseAddress(address: string): string {
  return NO_REVEAL.test(address.trim()) ? address : disguiseHost(address);
}

// --- Free-text masking ------------------------------------------------------------

// A name lacking dots and colons (`backup`) doubles as a plain word, so it only matches
// in the exact spelling it is stored with: "Backup restored." remains readable.
const isSingleLabel = (address: string): boolean => !/[.:]/.test(address);

/** All addresses known to the host list (hostnames and forward ends), trimmed and
 *  deduped exactly, so each spelling keeps the disguise of its own card; ordered by
 *  first appearance and then longest first, so a name is never truncated by a shorter
 *  one that it begins with. */
export function collectAddresses(list: HostPayload[]): string[] {
  const seen = new Set<string>();
  for (const h of list) {
    const ends = h.localForwards.flatMap((f) => [f.remoteHost, f.bindAddress ?? '']);
    for (const raw of [h.hostname, ...ends]) {
      const a = raw.trim();
      if (a && !NO_REVEAL.test(a)) seen.add(a);
    }
  }
  return [...seen].sort((a, b) => b.length - a.length);
}

const RE_OCTET = String.raw`(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)`;
const RE_IPV4 = String.raw`${RE_OCTET}(?:\.${RE_OCTET}){3}`;
const RE_HEXGROUP = '[0-9a-fA-F]{1,4}';
const RE_HEXGROUPS = `${RE_HEXGROUP}(?::${RE_HEXGROUP}){0,6}`;
// Either all eight groups or the `::` compressed form: a time (12:30:45), a MAC or a
// forward's `port:host:port` is never mistaken for one. An embedded IPv4 tail is tried
// first, otherwise the match would end before it and leave the real prefix behind.
const RE_IPV6 =
  `(?:${RE_HEXGROUP}:){6}${RE_IPV4}|(?:${RE_HEXGROUPS})?::(?:${RE_HEXGROUP}:){0,5}${RE_IPV4}|` +
  `(?:${RE_HEXGROUP}:){7}${RE_HEXGROUP}|(?:${RE_HEXGROUPS})?::(?:${RE_HEXGROUPS})?`;
// A token is standalone: it is not part of a word, a path or a base64 fingerprint. A dot
// closes it only if no word comes after, so `10.0.0.1.5` isn't `10.0.0.1` and `nas.local`
// isn't `nas`.
const RE_EDGE_START = String.raw`(^|[^\w.+/\\-])`;
const RE_EDGE_END = String.raw`(?=$|[^\w.+-]|\.(?!\w))`;
const RE_DOMAIN = String.raw`[a-zA-Z0-9-]+(?:\.[a-zA-Z0-9-]+)+`;
// Spots where the core names a ProxyJump hop or a tunnelled target, which no host entry
// may know about: a dotted name there gets masked, a single-label alias stays readable.
const RE_HOP = `ProxyJump (?:via|hop|cycle detected at) '|connecting via '|open tunnel to `;

const escapeForRegex = (s: string): string => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
// Matches either case without using the `i` flag, since that would fold single-label names too.
const ignoreCase = (s: string): string =>
  s.replace(/[a-z]/gi, (c) => `[${c.toLowerCase()}${c.toUpperCase()}]`);

/** Disguise each address found in `text`: the known names (each one gets the exact
 *  disguise its card shows; single-label ones only as stored, the others in any case,
 *  and an unknown case variant like the first spelling seen), IPv4 and IPv6 literals,
 *  the domain of a `user@domain`, and a dotted name where the core names a ProxyJump
 *  hop. Ports, brackets and quotes around an address are left alone, as are loopback
 *  and wildcards, fingerprints, versions and paths. Single pass, so a disguise is never
 *  masked a second time. Lookbehind is not used, since older WKWebView rejects it: the
 *  text preceding a token is captured and put back. */
export function buildDisguiser(known: readonly string[]): (text: string) => string {
  const exact = new Set(known);
  const firstSeen = new Map<string, string>();
  for (const k of known)
    if (!isSingleLabel(k) && !firstSeen.has(k.toLowerCase())) firstSeen.set(k.toLowerCase(), k);
  // A single caseless pattern per dotted name; the spelling is determined after matching.
  const names = known
    .filter((k) => isSingleLabel(k) || firstSeen.get(k.toLowerCase()) === k)
    .map((k) => (isSingleLabel(k) ? escapeForRegex(k) : ignoreCase(escapeForRegex(k))));
  const token = [...names, RE_IPV4, RE_IPV6].join('|');
  // After a hop, known names and literals are tried before DOMAIN, keeping their disguise.
  const re = new RegExp(
    `${RE_EDGE_START}(${token})${RE_EDGE_END}|(${RE_HOP})(${token}|${RE_DOMAIN})${RE_EDGE_END}|@(${RE_DOMAIN})${RE_EDGE_END}`,
    'g'
  );
  const disguise = (a: string): string =>
    disguiseAddress(exact.has(a) ? a : (firstSeen.get(a.toLowerCase()) ?? a));
  return (text) =>
    text.replace(
      re,
      (_, pre?: string, address?: string, hop?: string, hopAddress?: string, domain?: string) => {
        if (address !== undefined) return `${pre}${disguise(address)}`;
        if (hopAddress !== undefined) return `${hop}${disguise(hopAddress)}`;
        return `@${disguiseAddress(domain ?? '')}`;
      }
    );
}

/** Masks addresses in error text while streamer mode is on, otherwise gives it back unchanged.
 *  It runs at render time, so toggling the mode re-renders whatever is already shown. */
export const disguiseText = derived([privacyMode, inventory], ([on, list]) =>
  on ? buildDisguiser(collectAddresses(list)) : (text: string) => text
);
