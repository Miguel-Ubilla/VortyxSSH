import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';
import type { ReleaseNoticePayload } from '#lib/backend/contract.ts';
import { pendingRelease, hideReleaseNotice, announceRelease } from '#lib/app/release.ts';
import { onReleaseAvailable } from '#lib/backend/dispatch.ts';

const info: ReleaseNoticePayload = {
  version: '1.2.0',
  url: 'https://github.com/Miguel-Ubilla/VortyxSSH/releases/tag/v1.2.0',
  tag: 'v1.2.0'
};

describe('update banner store', () => {
  beforeEach(() => hideReleaseNotice());

  it('starts hidden', () => {
    expect(get(pendingRelease)).toBeNull();
  });

  it('offerUpdate shows the update; dismiss hides it', () => {
    announceRelease(info);
    expect(get(pendingRelease)).toEqual(info);
    hideReleaseNotice();
    expect(get(pendingRelease)).toBeNull();
  });

  it('applyUpdateAvailable routes an release-available event into the banner', () => {
    onReleaseAvailable({ info });
    expect(get(pendingRelease)).toEqual(info);
  });
});

// No component-test harness exists here, so the banner's action is protected at source
// level — only the literal shape is caught, not what the button renders. Should the banner
// stop calling `installRelease`, the button would be left doing nothing.
describe('update banner action', () => {
  const banner = readFileSync(fileURLToPath(new URL('./ReleaseBanner.svelte', import.meta.url)), 'utf8');

  it('invokes installRelease and keeps a link to the release page', () => {
    expect(banner).toMatch(/installRelease/);
    expect(banner).toMatch(/showReleasePage\(info\.url\)/);
  });
});
