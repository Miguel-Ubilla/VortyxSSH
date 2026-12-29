import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';
import { activeTarget } from '#lib/app/activeTarget.ts';

// The invariant of exactly one active item: Content displays a selector or
// a session, never the two together. Since activeEntity is one tagged value, exclusivity
// is structural — these tests check the transitions that a user drives.
describe('activeEntity — exactly one active', () => {
  beforeEach(() => activeTarget.selectDashboard());

  it('defaults to the dashboard selector', () => {
    expect(get(activeTarget)).toEqual({ kind: 'dashboard' });
  });

  it('activating a session deactivates the selectors', () => {
    activeTarget.selectSnippets();
    activeTarget.activateSession(7);
    expect(get(activeTarget)).toEqual({ kind: 'session', id: 7 });
  });

  it('selecting a selector deactivates the active session', () => {
    activeTarget.activateSession(7);
    activeTarget.selectDashboard();
    expect(get(activeTarget)).toEqual({ kind: 'dashboard' });
  });

  it('the two selectors are mutually exclusive', () => {
    activeTarget.selectSnippets();
    expect(get(activeTarget)).toEqual({ kind: 'snippets' });
    activeTarget.selectDashboard();
    expect(get(activeTarget)).toEqual({ kind: 'dashboard' });
  });
});
