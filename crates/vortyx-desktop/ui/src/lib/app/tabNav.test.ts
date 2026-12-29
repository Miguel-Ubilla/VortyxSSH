import { describe, expect, it, vi } from 'vitest';
import { get } from 'svelte/store';

// Giving each test a fresh module graph isolates the sessions id counter and the active
// entity singleton. navigation, sessions and activeEntity belong to
// the same graph, so re-importing all three keeps them consistent.
async function fresh() {
  vi.resetModules();
  const nav = await import('#lib/app/tabNav.ts');
  const { tabs } = await import('#lib/app/tabs.ts');
  const { activeTarget } = await import('#lib/app/activeTarget.ts');
  return { ...nav, tabs, activeTarget };
}

describe('navigation actions', () => {
  it('spawning a session appends it and makes it active', async () => {
    const { openSessionTab, tabs, activeTarget } = await fresh();
    const s = openSessionTab('terminal', 'web-1');
    expect(get(tabs)).toHaveLength(1);
    expect(get(activeTarget)).toEqual({ kind: 'session', id: s.id });
  });

  it('allocates unique, monotonic ids', async () => {
    const { openSessionTab } = await fresh();
    const a = openSessionTab('terminal', 'a');
    const b = openSessionTab('sftp', 'b');
    expect(b.id).toBeGreaterThan(a.id);
  });

  it('closing the active session removes only it and falls back to the dashboard', async () => {
    const { openSessionTab, closeSessionTab, tabs, activeTarget } = await fresh();
    const a = openSessionTab('terminal', 'a');
    const b = openSessionTab('sftp', 'b'); // b turns into the active session
    closeSessionTab(b.id);
    expect(get(tabs).map((s) => s.id)).toEqual([a.id]);
    expect(get(activeTarget)).toEqual({ kind: 'dashboard' });
  });

  it('closing an inactive session leaves the active entity untouched', async () => {
    const { openSessionTab, closeSessionTab, activeTarget } = await fresh();
    const a = openSessionTab('terminal', 'a');
    const b = openSessionTab('sftp', 'b'); // b is the active one
    closeSessionTab(a.id);
    expect(get(activeTarget)).toEqual({ kind: 'session', id: b.id });
  });
});
