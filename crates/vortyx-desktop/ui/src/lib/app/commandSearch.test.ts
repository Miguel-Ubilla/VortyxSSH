import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';
import type { LinkStatePayload, HostPayload } from '#lib/backend/contract.ts';
import type { Tab } from '#lib/app/tabs.ts';
import {
  commandSearch,
  searchEntries,
  entriesSignature,
  stepIndex,
  hostDotStatus
} from '#lib/app/commandSearch.ts';

function host(name: string, extra: Partial<HostPayload> = {}): HostPayload {
  return {
    name,
    hostname: `${name}.example.com`,
    user: 'deploy',
    port: 22,
    tags: [],
    source: 'manual',
    hasKey: false,
    monitoring: 'ssh',
    localForwards: [],
    tunnelAutostart: false,
    forwardAgent: false,
    ...extra
  };
}

function session(id: number, hostName: string, kind: Tab['kind'] = 'terminal'): Tab {
  return { id, kind, hostName, status: 'connecting' };
}

describe('paletteItems — filter & sections', () => {
  const hosts = [host('web-1', { tags: ['prod'] }), host('db-1', { user: 'root' }), host('web-2')];
  const sessions = [session(1, 'web-1', 'terminal'), session(2, 'db-1', 'sftp')];

  it('navigator lists sessions first, then hosts, then commands', () => {
    const items = searchEntries('navigate', hosts, sessions, '');
    expect(items.map((i) => i.kind)).toEqual(['session', 'session', 'host', 'host', 'host', 'command']);
  });

  it('matches the streamer command by its label, in the navigator only', () => {
    const toggle = { kind: 'command', id: 'toggle-streamer', label: 'Toggle streamer mode' };
    expect(searchEntries('navigate', hosts, sessions, 'streamer')).toEqual([toggle]);
    expect(searchEntries('navigate', hosts, sessions, 'toggle mode')).toEqual([toggle]);
    expect(searchEntries('navigate', hosts, sessions, 'web')).not.toContainEqual(toggle);
    expect(searchEntries('pickHost', hosts, sessions, 'streamer')).toEqual([]);
  });

  it('picker lists only hosts', () => {
    const items = searchEntries('pickHost', hosts, sessions, '');
    expect(items.every((i) => i.kind === 'host')).toBe(true);
    expect(items).toHaveLength(3);
  });

  it('filters hosts by name, hostname, user and tags', () => {
    expect(searchEntries('pickHost', hosts, [], 'web').map((i) => i.kind === 'host' && i.host.name)).toEqual([
      'web-1',
      'web-2'
    ]);
    expect(searchEntries('pickHost', hosts, [], 'root')).toHaveLength(1); // db-1 matched by user
    expect(searchEntries('pickHost', hosts, [], 'prod')).toHaveLength(1); // web-1 matched by tag
    expect(searchEntries('pickHost', hosts, [], 'example.com')).toHaveLength(3); // by hostname
  });

  it('requires every whitespace-separated token to match (AND)', () => {
    expect(
      searchEntries('pickHost', hosts, [], 'web prod').map((i) => i.kind === 'host' && i.host.name)
    ).toEqual(['web-1']);
    expect(searchEntries('pickHost', hosts, [], 'web root')).toHaveLength(0);
  });

  it('filters sessions by host name and kind in the navigator', () => {
    expect(
      searchEntries('navigate', [], sessions, 'sftp').map((i) => i.kind === 'session' && i.session.id)
    ).toEqual([2]);
    expect(searchEntries('navigate', [], sessions, 'web')).toHaveLength(1);
  });

  it('an empty query keeps everything', () => {
    expect(searchEntries('navigate', hosts, sessions, '   ')).toHaveLength(6);
  });

  it('lists a shared host name once, as its first host, whatever the query', () => {
    const twins = [host('web-1'), host('web-1', { hostname: 'twin.example.com' })];
    expect(searchEntries('pickHost', twins, [], '')).toEqual([{ kind: 'host', host: twins[0] }]);
    expect(searchEntries('navigate', twins, [], 'twin')).toHaveLength(0);
  });
});

describe('paletteSignature — stable across volatile updates', () => {
  it('is identical when only a session status changes (no spurious highlight reset)', () => {
    const connecting = searchEntries('navigate', [host('web-1')], [session(1, 'web-1')], '');
    const connected = searchEntries(
      'navigate',
      [host('web-1')],
      [{ ...session(1, 'web-1'), status: 'connected' }],
      ''
    );
    expect(entriesSignature(connecting)).toBe(entriesSignature(connected));
  });

  it('changes when a row is added, removed, or reordered', () => {
    const base = searchEntries('navigate', [host('web-1'), host('web-2')], [], '');
    expect(entriesSignature(base)).not.toBe(
      entriesSignature(searchEntries('navigate', [host('web-1')], [], ''))
    );
    expect(entriesSignature(base)).not.toBe(
      entriesSignature(searchEntries('navigate', [host('web-2'), host('web-1')], [], ''))
    );
  });

  it('changes when a session row appears', () => {
    const withoutSession = searchEntries('navigate', [host('web-1')], [], '');
    const withSession = searchEntries('navigate', [host('web-1')], [session(1, 'web-1')], '');
    expect(entriesSignature(withoutSession)).not.toBe(entriesSignature(withSession));
  });

  it('changes when the query drops the command row', () => {
    const all = searchEntries('navigate', [host('web-1')], [], '');
    const hostOnly = searchEntries('navigate', [host('web-1')], [], 'web');
    expect(entriesSignature(all)).toBe(`h:web-1\u0000c:toggle-streamer`);
    expect(entriesSignature(hostOnly)).toBe('h:web-1');
  });
});

describe('nextIndex — wrapping selection', () => {
  it('moves forward and wraps past the end', () => {
    expect(stepIndex(0, 1, 3)).toBe(1);
    expect(stepIndex(2, 1, 3)).toBe(0);
  });

  it('moves back and wraps past the start', () => {
    expect(stepIndex(0, -1, 3)).toBe(2);
    expect(stepIndex(1, -1, 3)).toBe(0);
  });

  it('stays at 0 for an empty list', () => {
    expect(stepIndex(0, 1, 0)).toBe(0);
    expect(stepIndex(0, -1, 0)).toBe(0);
  });
});

describe('hostStatusDot — connection state → dot', () => {
  const dot = (status: LinkStatePayload | undefined) => hostDotStatus(status);
  it('connected is ok, failed is offline, everything else neutral', () => {
    expect(dot({ kind: 'connected' })).toBe('ok');
    expect(dot({ kind: 'failed', message: 'x' })).toBe('off');
    expect(dot({ kind: 'connecting' })).toBe('unknown');
    expect(dot({ kind: 'unknown' })).toBe('unknown');
    expect(dot(undefined)).toBe('unknown');
  });
});

describe('palette store — modes & picker resolution', () => {
  beforeEach(() => commandSearch.close());

  it('open() shows the navigator', () => {
    commandSearch.open();
    expect(get(commandSearch)).toEqual({ open: true, mode: 'navigate' });
  });

  it('pickHost() resolves with the chosen host and closes', async () => {
    const pending = commandSearch.pickHost();
    expect(get(commandSearch)).toEqual({ open: true, mode: 'pickHost' });
    const chosen = host('web-1');
    commandSearch.choose(chosen);
    await expect(pending).resolves.toEqual(chosen);
    expect(get(commandSearch)).toEqual({ open: false, mode: 'navigate' });
  });

  it('closing a pending picker resolves null', async () => {
    const pending = commandSearch.pickHost();
    commandSearch.close();
    await expect(pending).resolves.toBeNull();
  });

  it('opening the navigator cancels a pending picker (resolves null)', async () => {
    const pending = commandSearch.pickHost();
    commandSearch.open();
    await expect(pending).resolves.toBeNull();
    expect(get(commandSearch)).toEqual({ open: true, mode: 'navigate' });
  });
});
