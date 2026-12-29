import { expect, test, type Page } from '@playwright/test';

// Export and import of the configuration. The e2e suite runs on the static SPA without
// Tauri, so `__TAURI_INTERNALS__` is stubbed at the boundary: `backup_inspect` answers
// like the engine does — a protected file stays locked until the right password is given,
// and always reports the version that wrote it.
const HOSTS = [
  {
    name: 'web-1',
    hostname: 'web-1.example.com',
    user: 'deploy',
    port: 22,
    tags: [],
    source: 'manual',
    hasKey: true,
    localForwards: [],
    tunnelAutostart: false,
    forwardAgent: false
  }
];

const PASSWORD = 'correct horse';

async function boot(page: Page, backupVersion: string): Promise<void> {
  await page.addInitScript(
    ({ hosts, password, backupVersion }) => {
      let cbid = 0;
      const win = window as unknown as Record<string, unknown>;
      const compat = (v: string) => (v === '1.0.0' ? 'same' : v > '1.0.0' ? 'newer' : 'older');

      (win as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
        invoke: (cmd: string, args: Record<string, unknown>) => {
          switch (cmd) {
            case 'fetch_inventory':
              return Promise.resolve(hosts);
            case 'plugin:app|version':
              return Promise.resolve('1.0.0');
            case 'read_update_prefs':
              return Promise.resolve({ checkOnStartup: true, skipVersion: '' });
            case 'configure_tray':
              return Promise.resolve({ available: true, minimize: true });
            case 'backup_export':
              ((win.__exports ??= []) as unknown[]).push({ ...args });
              return Promise.resolve('/home/me/vortyx-backup.json');
            case 'backup_choose':
              return Promise.resolve('/home/me/vortyx-backup.json');
            case 'backup_inspect': {
              const given = args.password as string | null;
              const state = !given ? 'passwordRequired' : given === password ? 'ready' : 'wrongPassword';
              return Promise.resolve({
                state,
                appVersion: backupVersion,
                createdAt: '2026-12-29T10:00:00Z',
                encrypted: true,
                compat: compat(backupVersion),
                hosts: state === 'ready' ? 3 : 0,
                snippets: state === 'ready' ? 2 : 0,
                keys: state === 'ready' ? 1 : 0,
                hasSecrets: state === 'ready',
                missing: state === 'ready' ? ['ui'] : []
              });
            }
            case 'backup_import':
              ((win.__imports ??= []) as unknown[]).push({ ...args });
              return Promise.resolve({
                hostsAdded: 2,
                hostsUpdated: 1,
                snippetsAdded: 2,
                snippetsUpdated: 0,
                keysAdded: 1,
                keysReused: 0,
                hostsWithoutKey: 0,
                ui: null
              });
            case 'plugin:event|listen':
              return Promise.resolve(cbid);
            default:
              return Promise.resolve(null);
          }
        },
        transformCallback: (cb: unknown) => {
          const id = ++cbid;
          win[`__cb${id}`] = cb;
          return id;
        }
      };
    },
    { hosts: HOSTS, password: PASSWORD, backupVersion }
  );
  await page.goto('/');
  await expect(page.getByText('web-1', { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Settings' }).click();
}

const calls = (page: Page, name: '__exports' | '__imports') =>
  page.evaluate((n) => (window as unknown as Record<string, unknown[]>)[n] ?? [], name);

test('exporting asks for a matching password of enough characters, then saves it sealed', async ({
  page
}) => {
  await boot(page, '1.0.0');
  await page.getByRole('button', { name: 'Export…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Export configuration' });

  await dialog.getByLabel('Password', { exact: true }).fill('short');
  await dialog.getByLabel('Repeat the password').fill('short');
  await dialog.getByRole('button', { name: 'Save backup…' }).click();
  await expect(dialog.getByText('at least 8 characters')).toBeVisible();

  await dialog.getByLabel('Password', { exact: true }).fill(PASSWORD);
  await dialog.getByLabel('Repeat the password').fill('another one');
  await dialog.getByRole('button', { name: 'Save backup…' }).click();
  await expect(dialog.getByText('The passwords do not match.')).toBeVisible();
  expect(await calls(page, '__exports')).toHaveLength(0);

  await dialog.getByLabel('Repeat the password').fill(PASSWORD);
  await dialog.getByRole('button', { name: 'Save backup…' }).click();
  await expect(dialog.getByText('Backup saved to /home/me/vortyx-backup.json')).toBeVisible();
  const [sent] = (await calls(page, '__exports')) as Array<{ password: string }>;
  expect(sent.password).toBe(PASSWORD);
});

test('exporting without protection sends no password', async ({ page }) => {
  await boot(page, '1.0.0');
  await page.getByRole('button', { name: 'Export…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Export configuration' });

  await dialog.getByRole('checkbox', { name: /Protect with a password/ }).uncheck();
  await expect(dialog.getByText(/leaves out saved passwords and private keys/)).toBeVisible();
  await dialog.getByRole('button', { name: 'Save backup…' }).click();
  await expect(dialog.getByText(/Backup saved to/)).toBeVisible();
  const [sent] = (await calls(page, '__exports')) as Array<{ password: string | null }>;
  expect(sent.password).toBeNull();
});

test('importing a protected backup shows its version, asks for the password and imports', async ({
  page
}) => {
  await boot(page, '1.0.0');
  await page.getByRole('button', { name: 'Import…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Import configuration' });

  await expect(dialog.getByText('Made with Vortyx SSH 1.0.0')).toBeVisible();
  await expect(dialog.getByText('Protected with a password')).toBeVisible();

  const password = dialog.getByLabel('Password');
  await password.fill('not the one');
  await dialog.getByRole('button', { name: 'Unlock' }).click();
  await expect(dialog.getByText('Wrong password, or the file is damaged.')).toBeVisible();

  await password.fill(PASSWORD);
  await dialog.getByRole('button', { name: 'Unlock' }).click();
  await expect(dialog.getByText('3 hosts · 2 snippets · 1 SSH keys')).toBeVisible();

  await dialog.getByRole('button', { name: 'Import', exact: true }).click();
  await expect(dialog.getByText(/Imported: 2 new and 1 updated hosts/)).toBeVisible();
  const [sent] = (await calls(page, '__imports')) as Array<{ password: string }>;
  expect(sent.password).toBe(PASSWORD);
});

test('a backup from a newer version recommends updating first', async ({ page }) => {
  await boot(page, '2.0.0');
  await page.getByRole('button', { name: 'Import…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Import configuration' });

  // The warning shows before any password is typed.
  await expect(dialog.getByText(/newer version \(2\.0\.0\) than yours \(1\.0\.0\)/)).toBeVisible();
  await expect(dialog.getByText(/Update the app first/)).toBeVisible();
});

test('a backup from an older version says what it lacks', async ({ page }) => {
  await boot(page, '0.1.0');
  await page.getByRole('button', { name: 'Import…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Import configuration' });

  await expect(dialog.getByText(/older version \(0\.1\.0\)/)).toBeVisible();
  await dialog.getByLabel('Password').fill(PASSWORD);
  await dialog.getByRole('button', { name: 'Unlock' }).click();
  await expect(dialog.getByText('Not in this file: interface preferences.')).toBeVisible();
});
