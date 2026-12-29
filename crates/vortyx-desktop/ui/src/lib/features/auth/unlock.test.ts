import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';
import { requestUnlock, unlockPrompt, unlockQueue, resolveUnlock } from '#lib/features/auth/unlock.ts';

const web = { hostName: 'web-1', keyPath: '/home/me/.ssh/id_ed25519' };
const db = { hostName: 'db-1', keyPath: '/home/me/.ssh/other' };

describe('passphrase prompt queue', () => {
  beforeEach(() => unlockQueue.set([]));

  it('queues one prompt per key, oldest first', () => {
    let queue = requestUnlock([], web);
    queue = requestUnlock(queue, db);
    // The same unlock also covers another host that uses the same key.
    queue = requestUnlock(queue, { hostName: 'web-2', keyPath: web.keyPath });
    expect(queue).toEqual([web, db]);
  });

  it('shows the first waiting key, then the next once it is settled', () => {
    unlockQueue.set([web, db]);
    expect(get(unlockPrompt)).toEqual(web);

    resolveUnlock(web.keyPath);
    expect(get(unlockPrompt)).toEqual(db);

    resolveUnlock(db.keyPath);
    expect(get(unlockPrompt)).toBeNull();
  });
});
