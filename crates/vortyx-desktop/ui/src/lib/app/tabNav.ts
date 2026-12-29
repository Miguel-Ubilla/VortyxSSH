import { get } from 'svelte/store';
import { activeTarget } from '#lib/app/activeTarget.ts';
import { tabs, type Tab, type TabKind } from '#lib/app/tabs.ts';

// Navigation actions built from smaller ones, which keep the sessions list and the active
// entity in sync. A spawn adds a session and makes it active (both spawn
// paths behave this way); closing the active session returns to the Dashboard so Content
// never ends up pointing at a closed tab.
export function openSessionTab(kind: TabKind, hostName: string): Tab {
  const session = tabs.spawn(kind, hostName);
  activeTarget.activateSession(session.id);
  return session;
}

export function closeSessionTab(id: number): void {
  const active = get(activeTarget);
  if (active.kind === 'session' && active.id === id) {
    activeTarget.selectDashboard();
  }
  tabs.close(id);
}
