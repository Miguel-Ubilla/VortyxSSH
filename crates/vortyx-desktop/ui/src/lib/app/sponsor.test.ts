import { describe, expect, it } from 'vitest';
import { get } from 'svelte/store';
import { sponsorDialog } from '#lib/app/sponsor.ts';

// The support overlay boils down to an open/close flag; check that it begins closed
// and toggles, which keeps the footer button and the modal in sync.
describe('support store', () => {
  it('starts closed', () => {
    expect(get(sponsorDialog)).toBe(false);
  });

  it('open() and close() flip the flag', () => {
    sponsorDialog.open();
    expect(get(sponsorDialog)).toBe(true);
    sponsorDialog.close();
    expect(get(sponsorDialog)).toBe(false);
  });
});
