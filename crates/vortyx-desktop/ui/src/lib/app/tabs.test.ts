import { describe, expect, it } from 'vitest';
import { get } from 'svelte/store';
import { tabs, tabLabel, tabTitle, tabStatusDot } from '#lib/app/tabs.ts';

// The sessions list feeds the sidebar rows and the terminal layer. Ids are monotonic (never reused) and every session holds the backend
// `termId` after `shell_attach` resolves; the status controls the row dot.
describe('sessions store', () => {
  it('spawns with connecting status and a fresh monotonic id', () => {
    const a = tabs.spawn('terminal', 'web-1');
    const b = tabs.spawn('sftp', 'db-1');
    expect(b.id).toBeGreaterThan(a.id);
    expect(a.status).toBe('connecting');
    expect(a.termId).toBeUndefined();
    tabs.close(a.id);
    tabs.close(b.id);
  });

  it('records the backend termId and updates status without touching other rows', () => {
    const a = tabs.spawn('terminal', 'web-1');
    const b = tabs.spawn('terminal', 'db-1');

    tabs.setTermId(a.id, 99);
    tabs.setStatus(a.id, 'connected');

    const list = get(tabs);
    const rowA = list.find((s) => s.id === a.id);
    const rowB = list.find((s) => s.id === b.id);
    expect(rowA).toMatchObject({ termId: 99, status: 'connected' });
    // The neighbouring row is unchanged — an update by id must not leak into other rows.
    expect(rowB?.termId).toBeUndefined();
    expect(rowB?.status).toBe('connecting');

    tabs.close(a.id);
    tabs.close(b.id);
  });

  it('closing removes only the target', () => {
    const a = tabs.spawn('terminal', 'web-1');
    const b = tabs.spawn('terminal', 'db-1');
    tabs.close(a.id);
    const ids = get(tabs).map((s) => s.id);
    expect(ids).toContain(b.id);
    expect(ids).not.toContain(a.id);
    tabs.close(b.id);
  });

  it('shows the host name alone but keeps the type in the accessible title', () => {
    const s = tabs.spawn('terminal', 'web-1');
    // The visible label omits the type (the row icon conveys it); the title keeps it.
    expect(tabLabel(s)).toBe('web-1');
    expect(tabTitle(s)).toBe('web-1 · terminal');
    expect(tabStatusDot.connected).toBe('ok');
    expect(tabStatusDot.failed).toBe('crit');
    expect(tabStatusDot.connecting).toBe('unknown');
    // A session that has ended looks like an offline host, not like a failure.
    expect(tabStatusDot.closed).toBe('off');
    tabs.close(s.id);
  });
});
