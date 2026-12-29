import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';
import { loginLabel, loginPrompt, loginQueue, resolveLogin } from '#lib/features/auth/login.ts';

const sftp = { requestId: 1, hostName: 'nas', login: 'admin@10.0.0.5', retry: false, newHostKey: null };
const terminal = { requestId: 2, hostName: 'db', login: 'root@10.0.0.6', retry: false, newHostKey: null };

describe('password prompt queue', () => {
  beforeEach(() => loginQueue.set([]));

  it('shows the oldest waiting login, then the next once it is settled', () => {
    loginQueue.set([sftp, terminal]);
    expect(get(loginPrompt)).toEqual(sftp);

    resolveLogin(sftp.requestId);
    expect(get(loginPrompt)).toEqual(terminal);

    resolveLogin(terminal.requestId);
    expect(get(loginPrompt)).toBeNull();
  });

  it('settling a request nobody shows changes nothing', () => {
    loginQueue.set([sftp]);
    resolveLogin(99);
    expect(get(loginQueue)).toEqual([sftp]);
  });
});

describe('displayLogin', () => {
  it('keeps the user and masks only the host in streamer mode', () => {
    expect(loginLabel('root@10.0.0.5', false)).toBe('root@10.0.0.5');
    const masked = loginLabel('root@10.0.0.5', true);
    expect(masked.startsWith('root@')).toBe(true);
    expect(masked).not.toContain('10.0.0.5');
  });
});
