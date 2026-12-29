import { expect, test, type Page } from '@playwright/test';
import { cardAction, openCardMenu } from './cardMenu.ts';

// CRUD for host management. The e2e suite runs on the static SPA; since Tauri is
// missing, `__TAURI_INTERNALS__` gets stubbed at the boundary. The stub keeps
// state: save/delete modify an in-memory list, and `rescan_inventory` replays that list as an
// `inventory-loaded` event via the same listener the app registers — so a save/delete
// makes a round trip into the dashboard grid just as the real backend would drive it.
const HOSTS = [
  {
    name: 'web-1',
    hostname: 'web-1.example.com',
    user: 'deploy',
    port: 22,
    tags: ['prod'],
    source: 'manual',
    hasKey: true,
    localForwards: [],
    tunnelAutostart: false,
    forwardAgent: false
  },
  {
    name: 'imported',
    hostname: 'imported.example.com',
    user: 'root',
    port: 22,
    tags: [],
    source: 'sshConfig',
    hasKey: false,
    localForwards: [],
    tunnelAutostart: false,
    forwardAgent: false
  },
  {
    name: 'api-1',
    hostname: 'api-1.example.com',
    user: 'deploy',
    port: 22,
    tags: ['prod', 'api'],
    source: 'manual',
    hasKey: true,
    localForwards: [],
    tunnelAutostart: false,
    forwardAgent: false
  }
];

async function boot(page: Page, seed: Array<Record<string, unknown>> = HOSTS): Promise<void> {
  await page.addInitScript(
    ({ hosts }) => {
      let cbid = 0;
      const listeners: Record<string, number[]> = {};
      const state: { hosts: Array<Record<string, unknown>> } = { hosts: hosts.map((h) => ({ ...h })) };
      const win = window as unknown as Record<string, unknown>;

      function fire(event: string, payload: unknown): void {
        for (const id of listeners[event] ?? []) {
          const cb = win[`__cb${id}`] as ((e: unknown) => void) | undefined;
          cb?.({ event, id, payload });
        }
      }

      (win as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
        invoke: (cmd: string, args: Record<string, unknown>) => {
          switch (cmd) {
            case 'fetch_inventory':
              return Promise.resolve([...state.hosts]);
            case 'rescan_inventory':
              // The real command reloads + restarts pollers, and afterwards broadcasts the list.
              setTimeout(() => fire('inventory-loaded', [...state.hosts]), 0);
              return Promise.resolve(null);
            case 'upsert_host_entry': {
              // Upsert by name as a manual host; the outbound view (HostPayload) leaves out the
              // secret fields that the input held, mirroring the backend map.
              const h = args.input as Record<string, unknown> & { name: string; identityFile?: string };
              const view = {
                name: h.name,
                hostname: h.hostname,
                user: h.user,
                port: h.port,
                tags: (h.tags as string[]) ?? [],
                notes: h.notes,
                icon: h.icon,
                source: 'manual',
                hasKey: !!h.identityFile,
                localForwards: h.localForwards,
                tunnelAutostart: h.tunnelAutostart,
                forwardAgent: h.forwardAgent
              };
              const i = state.hosts.findIndex((x) => (x as { name: string }).name === view.name);
              if (i >= 0) state.hosts[i] = { ...state.hosts[i], ...view };
              else state.hosts.push(view);
              return Promise.resolve(null);
            }
            case 'remove_host_entry':
              state.hosts = state.hosts.filter((x) => (x as { name: string }).name !== args.name);
              return Promise.resolve(null);
            case 'list_recipes':
              return Promise.resolve([]);
            case 'plugin:event|listen': {
              const { event, handler } = args as { event: string; handler: number };
              (listeners[event] ||= []).push(handler);
              return Promise.resolve(cbid);
            }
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
    { hosts: seed }
  );
  await page.goto('/');
  // The default screen is the dashboard; the app booting is confirmed by the seeded cards.
  await expect(page.getByText(String(seed[0].name), { exact: true }).first()).toBeVisible();
}

test('adds a host and it appears as a card', async ({ page }) => {
  await boot(page);

  await page.getByRole('button', { name: 'Add host' }).click();
  const editor = page.getByRole('dialog', { name: 'Add host' });
  await expect(editor).toBeVisible();

  await editor.getByLabel('Name', { exact: true }).fill('db-1');
  await editor.getByLabel('Hostname / IP').fill('db-1.example.com');
  await editor.getByLabel('User').fill('postgres');
  await editor.getByRole('button', { name: 'Add host' }).click();

  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(page.getByText('db-1', { exact: true })).toBeVisible();
  await expect(page.getByText('postgres@db-1.example.com:22')).toBeVisible();
});

test('edits a manual host in place', async ({ page }) => {
  await boot(page);

  await cardAction(page, 'web-1', 'Edit');
  const editor = page.getByRole('dialog', { name: 'Edit host' });
  await expect(editor).toBeVisible();

  // On disk the name is the key, so it stays fixed while editing.
  await expect(editor.getByLabel(/^Name/)).toHaveAttribute('readonly', '');

  const hostname = editor.getByLabel('Hostname / IP');
  await hostname.fill('web-1b.example.com');
  await editor.getByRole('button', { name: 'Save' }).click();

  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(page.getByText('deploy@web-1b.example.com:22')).toBeVisible();
});

// A 1x1 PNG, enough for the browser to decode and the form to scale up.
const TINY_PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64'
);

test('a picked image replaces the initials on the card, and can be removed', async ({ page }) => {
  await boot(page);

  await cardAction(page, 'web-1', 'Edit');
  let editor = page.getByRole('dialog', { name: 'Edit host' });
  await editor.getByLabel('Icon', { exact: true }).setInputFiles({
    name: 'logo.png',
    mimeType: 'image/png',
    buffer: TINY_PNG
  });
  await expect(editor.getByTestId('icon-preview')).toBeVisible();
  await editor.getByRole('button', { name: 'Save' }).click();
  await expect(page.getByRole('dialog')).toHaveCount(0);

  const card = page.locator('[data-card]', { hasText: 'web-1.example.com' });
  await expect(card.locator('img[src^="data:image/png;base64,"]')).toBeVisible();

  await cardAction(page, 'web-1', 'Edit');
  editor = page.getByRole('dialog', { name: 'Edit host' });
  await expect(editor.getByTestId('icon-preview')).toBeVisible();
  await editor.getByRole('button', { name: 'Remove image' }).click();
  await editor.getByRole('button', { name: 'Save' }).click();
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(card.locator('img')).toHaveCount(0);
});

test('a file that is not a PNG or JPG is refused', async ({ page }) => {
  await boot(page);

  await cardAction(page, 'web-1', 'Edit');
  const editor = page.getByRole('dialog', { name: 'Edit host' });
  await editor.getByLabel('Icon', { exact: true }).setInputFiles({
    name: 'logo.gif',
    mimeType: 'image/gif',
    buffer: TINY_PNG
  });
  await expect(editor.getByText('Choose a PNG or JPG image.')).toBeVisible();
  await expect(editor.getByTestId('icon-preview')).toHaveCount(0);
});

test('the card menu opens under its own button, wherever the card sits', async ({ page }) => {
  const many = Array.from({ length: 16 }, (_, i) => ({
    ...HOSTS[0],
    name: `srv-${i + 1}`,
    hostname: `srv-${i + 1}.example.com`
  }));
  await page.setViewportSize({ width: 1100, height: 600 });
  await boot(page, many);

  for (const name of ['srv-1', 'srv-2', 'srv-3', 'srv-16']) {
    const trigger = page.getByRole('button', { name: `More actions for ${name}`, exact: true });
    await trigger.scrollIntoViewIfNeeded();
    await trigger.click();
    const menu = page.getByRole('menu', { name: `More actions for ${name}`, exact: true });
    await expect(menu).toBeVisible();

    const t = (await trigger.boundingBox())!;
    const m = (await menu.boundingBox())!;
    // Right edges line up, so a card at the window's right edge is never cut off…
    expect(Math.abs(m.x + m.width - (t.x + t.width))).toBeLessThanOrEqual(2);
    expect(m.x).toBeGreaterThanOrEqual(0);
    // …and it hugs the button on whichever side has room.
    const gap = m.y >= t.y ? m.y - (t.y + t.height) : t.y - (m.y + m.height);
    expect(gap).toBeGreaterThanOrEqual(0);
    expect(gap).toBeLessThanOrEqual(8);
    expect(m.y).toBeGreaterThanOrEqual(0);
    expect(m.y + m.height).toBeLessThanOrEqual(600);

    await page.keyboard.press('Escape');
    await expect(menu).toBeHidden();
  }
});

test.describe('on Linux', () => {
  test.use({ userAgent: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)' });

  test('agent forwarding is off until switched on, and stays on', async ({ page }) => {
    await boot(page);

    await cardAction(page, 'web-1', 'Edit');
    let editor = page.getByRole('dialog', { name: 'Edit host' });
    const agent = editor.getByRole('switch', { name: 'Forward SSH agent' });
    await expect(agent).toHaveAttribute('aria-checked', 'false');
    await agent.click();
    await editor.getByRole('button', { name: 'Save' }).click();
    await expect(page.getByRole('dialog')).toHaveCount(0);

    await cardAction(page, 'web-1', 'Edit');
    editor = page.getByRole('dialog', { name: 'Edit host' });
    await expect(editor.getByRole('switch', { name: 'Forward SSH agent' })).toHaveAttribute(
      'aria-checked',
      'true'
    );
  });
});

// A Windows user agent is what the Desktop Chrome device reports.
test('agent forwarding says it is not on Windows yet', async ({ page }) => {
  await boot(page);

  await cardAction(page, 'web-1', 'Edit');
  const editor = page.getByRole('dialog', { name: 'Edit host' });
  await expect(editor.getByRole('switch', { name: 'Forward SSH agent' })).toBeDisabled();
  await expect(editor.getByText('Not available on Windows yet.')).toBeVisible();
});

test('deletes a manual host after confirmation', async ({ page }) => {
  await boot(page);
  await expect(page.getByText('web-1', { exact: true })).toBeVisible();

  await cardAction(page, 'web-1', 'Delete');
  const confirm = page.getByRole('dialog', { name: 'Delete host' });
  await expect(confirm).toBeVisible();
  await confirm.getByRole('button', { name: 'Delete', exact: true }).click();

  await expect(page.getByText('web-1', { exact: true })).toHaveCount(0);
});

test('an SSH-config host is adopted by editing it', async ({ page }) => {
  await boot(page);

  // The import carries a mark, and nothing here can be deleted: it lives in
  // ~/.ssh/config, a file this app never writes.
  await expect(page.getByText('ssh config')).toBeVisible();
  await openCardMenu(page, 'imported');
  await expect(page.getByRole('menuitem', { name: 'Edit imported' })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: 'Delete imported' })).toHaveCount(0);
  await page.keyboard.press('Escape');

  await cardAction(page, 'imported', 'Edit');
  const editor = page.getByRole('dialog', { name: 'Edit host' });
  await expect(editor).toBeVisible();
  // The form explains what saving does, because the SSH config file itself is left unchanged.
  await expect(editor.getByText(/without modifying ~\/.ssh\/config/)).toBeVisible();

  await editor.getByLabel('Hostname / IP').fill('adopted.example.com');
  await editor.getByRole('button', { name: 'Save' }).click();

  // It is saved as a manual copy: the import badge disappears and delete becomes available.
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(page.getByText('root@adopted.example.com:22')).toBeVisible();
  await expect(page.getByText('ssh config')).toHaveCount(0);
  await openCardMenu(page, 'imported');
  await expect(page.getByRole('menuitem', { name: 'Delete imported' })).toHaveCount(1);
});

test('View options groups hosts under their first tag', async ({ page }) => {
  await boot(page);
  const trigger = page.getByRole('button', { name: 'View options' });
  const dot = trigger.locator('span.bg-accent');
  await expect(dot).toHaveCount(0);

  await trigger.focus();
  await page.keyboard.press('Enter');
  const panel = page.getByRole('dialog', { name: 'View options' });
  // Opaque: without a scrim, the cards behind must not be visible where blur isn't drawn.
  expect(await panel.evaluate((el) => getComputedStyle(el).backgroundColor)).toMatch(/^rgb\(/);
  const grouping = panel.getByRole('switch', { name: 'Group by tag' });
  await expect(grouping).toBeFocused();
  await page.keyboard.press('Space');
  await expect(grouping).toHaveAttribute('aria-checked', 'true');
  await expect(dot).toHaveCount(1);

  // api-1 has the tags "prod, api": a single card, shown under its first tag only.
  const prod = page.getByRole('region', { name: 'prod hosts' });
  await expect(prod.getByText('api-1', { exact: true })).toBeVisible();
  await expect(prod.getByText('web-1', { exact: true })).toBeVisible();
  await expect(page.getByRole('region', { name: 'api hosts' })).toHaveCount(0);
  await expect(page.getByText('api-1', { exact: true })).toHaveCount(1);
  await expect(page.getByRole('heading', { level: 2 })).toHaveText([/prod/, /Untagged/]);

  await page.keyboard.press('Escape');
  await expect(panel).toHaveCount(0);
  await expect(trigger).toBeFocused();

  // Pressing outside also closes it.
  await trigger.click();
  await expect(panel).toBeVisible();
  await page.getByRole('main').click({ position: { x: 4, y: 400 } });
  await expect(panel).toHaveCount(0);

  // Pressing `g` turns grouping off again.
  await page.keyboard.press('g');
  await expect(prod).toHaveCount(0);
  await expect(dot).toHaveCount(0);
});

test('folded sections stay folded across navigation and reload', async ({ page }) => {
  await boot(page);
  await page.keyboard.press('g');
  const header = () =>
    page.getByRole('region', { name: 'prod hosts' }).getByRole('button', { name: /^prod/ });

  await header().click();
  await expect(header()).toHaveAttribute('aria-expanded', 'false');
  await expect(page.getByText('web-1', { exact: true })).toBeHidden();
  await expect(page.getByText('imported', { exact: true })).toBeVisible();

  await page.getByRole('button', { name: 'Snippets', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Snippets' })).toBeVisible();
  await page.getByRole('button', { name: 'Dashboard', exact: true }).click();
  await expect(header()).toHaveAttribute('aria-expanded', 'false');

  await page.reload();
  await expect(header()).toHaveAttribute('aria-expanded', 'false');
  await expect(page.getByText('web-1', { exact: true })).toBeHidden();

  // Matches inside a folded section are shown by a search, and the fold comes back once it is cleared.
  const search = page.getByRole('searchbox', { name: 'Search hosts' });
  await search.fill('web');
  await expect(page.getByText('web-1', { exact: true })).toBeVisible();
  await expect(header()).toBeDisabled();
  await search.press('Escape');
  await expect(page.getByText('web-1', { exact: true })).toBeHidden();

  await header().focus();
  await page.keyboard.press('Enter');
  await expect(header()).toHaveAttribute('aria-expanded', 'true');
  await expect(page.getByText('web-1', { exact: true })).toBeVisible();
});

test('a host with a repeated tag renders once', async ({ page }) => {
  const errors: Error[] = [];
  page.on('pageerror', (e) => errors.push(e));
  await boot(page);

  await cardAction(page, 'web-1', 'Edit');
  const editor = page.getByRole('dialog', { name: 'Edit host' });
  await expect(editor.getByText('The first tag groups the host on the dashboard.')).toBeVisible();
  await editor.getByLabel('Tags').fill('prod, prod');
  await editor.getByRole('button', { name: 'Save' }).click();
  await expect(page.getByRole('dialog')).toHaveCount(0);

  await page.keyboard.press('g');
  const prod = page.getByRole('region', { name: 'prod hosts' });
  await expect(prod.getByText('web-1', { exact: true })).toHaveCount(1);
  await expect(prod.getByText('api-1', { exact: true })).toBeVisible();
  expect(errors).toEqual([]);
});

test('g is ignored under a modal and while typing', async ({ page }) => {
  await boot(page);
  const grouped = page.getByRole('region', { name: 'Untagged hosts' });

  // The Support dialog doesn't belong to the dashboard: g must not regroup the grid behind it.
  await page.getByRole('button', { name: 'Support Vortyx SSH' }).click();
  await expect(page.getByRole('dialog', { name: 'Support Vortyx SSH' })).toBeVisible();
  await page.keyboard.press('g');
  await page.keyboard.press('Escape');
  await expect(page.getByRole('dialog')).toHaveCount(0);

  // The same goes for behind the command palette, even when focus is off its input.
  await page.keyboard.press('Control+k');
  const palette = page.getByRole('dialog', { name: 'Command palette' });
  await palette.getByText('esc close').click();
  await page.keyboard.press('g');
  await expect(grouped).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(palette).toHaveCount(0);

  await page.getByRole('searchbox', { name: 'Search hosts' }).press('g');
  await expect(page.getByRole('searchbox', { name: 'Search hosts' })).toHaveValue('g');
  await expect(grouped).toHaveCount(0);

  // Outside both of them, that same key groups.
  await page.getByRole('searchbox', { name: 'Search hosts' }).press('Escape');
  await page.getByRole('searchbox', { name: 'Search hosts' }).blur();
  await page.keyboard.press('g');
  await expect(grouped).toBeVisible();
});

// Order of cards as named by the grips, from top-left to bottom-right.
async function cardOrder(page: Page): Promise<string[]> {
  const grips = page.getByRole('button', { name: /^Move / });
  return (await grips.evaluateAll((els) => els.map((el) => el.getAttribute('aria-label') ?? ''))).map(
    (label) => label.slice('Move '.length)
  );
}

// Drags a card by its grip, in small steps, onto the left half of another card.
async function dragOnto(page: Page, host: string, onto: string): Promise<void> {
  await page.getByText(host, { exact: true }).hover();
  const grip = await page.getByRole('button', { name: `Move ${host}` }).boundingBox();
  const target = await page.getByText(onto, { exact: true }).boundingBox();
  if (!grip || !target) throw new Error('card not on screen');
  await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2);
  await page.mouse.down();
  await page.mouse.move(target.x + 2, target.y + target.height / 2, { steps: 12 });
  await page.mouse.up();
}

test('View options sorts by name and status with the arrow keys', async ({ page }) => {
  await boot(page);
  await expect.poll(() => cardOrder(page)).toEqual(['web-1', 'imported', 'api-1']);

  await page.getByRole('button', { name: 'View options' }).click();
  const sort = page.getByRole('radiogroup', { name: 'Sort' });
  await expect(sort.getByRole('radio', { name: 'Custom' })).toHaveAttribute('aria-checked', 'true');
  // The popover moves focus to its first control in a `toggle` event that arrives after the
  // click: wait for that to settle, or it would take the focus away from the radio below.
  await expect(page.getByRole('dialog', { name: 'View options' }).getByRole('switch')).toBeFocused();
  await sort.getByRole('radio', { name: 'Custom' }).focus();
  await page.keyboard.press('ArrowRight');
  const byName = sort.getByRole('radio', { name: 'Name' });
  await expect(byName).toHaveAttribute('aria-checked', 'true');
  await expect(byName).toBeFocused();
  await expect.poll(() => cardOrder(page)).toEqual(['api-1', 'imported', 'web-1']);

  await page.keyboard.press('ArrowRight');
  await expect(sort.getByRole('radio', { name: 'Status' })).toHaveAttribute('aria-checked', 'true');
  await page.keyboard.press('ArrowRight');
  await expect(sort.getByRole('radio', { name: 'Custom' })).toHaveAttribute('aria-checked', 'true');

  await byName.click();
  await page.reload();
  await expect.poll(() => cardOrder(page)).toEqual(['api-1', 'imported', 'web-1']);
});

test('dragging a card by its grip reorders the grid and persists', async ({ page }) => {
  await boot(page);
  await dragOnto(page, 'api-1', 'web-1');
  await expect.poll(() => cardOrder(page)).toEqual(['api-1', 'web-1', 'imported']);
  await expect(
    page.locator('[aria-live="polite"]', { hasText: 'api-1 moved to position 1 of 3' })
  ).toHaveCount(1);

  await page.reload();
  await expect.poll(() => cardOrder(page)).toEqual(['api-1', 'web-1', 'imported']);

  // Nothing changes on Escape mid-drag, or on a release outside the grid.
  const grip = await page.getByRole('button', { name: 'Move imported' }).boundingBox();
  if (!grip) throw new Error('grip not on screen');
  await page.mouse.move(grip.x + 5, grip.y + 5);
  await page.mouse.down();
  await page.mouse.move(grip.x - 300, grip.y + 5, { steps: 8 });
  await page.keyboard.press('Escape');
  await page.mouse.up();
  await page.mouse.move(grip.x + 5, grip.y + 5);
  await page.mouse.down();
  await page.mouse.move(grip.x + 5, 10, { steps: 8 });
  await page.mouse.up();
  await expect.poll(() => cardOrder(page)).toEqual(['api-1', 'web-1', 'imported']);
});

test('a drag while sorted by name starts from the name order', async ({ page }) => {
  await boot(page);
  const options = page.getByRole('button', { name: 'View options' });
  await options.click();
  await page.getByRole('radio', { name: 'Name' }).click();
  await page.keyboard.press('Escape');
  await expect.poll(() => cardOrder(page)).toEqual(['api-1', 'imported', 'web-1']);

  // The sort stays as it was after a cancelled drag.
  const grip = await page.getByRole('button', { name: 'Move web-1' }).boundingBox();
  if (!grip) throw new Error('grip not on screen');
  await page.mouse.move(grip.x + 5, grip.y + 5);
  await page.mouse.down();
  await page.mouse.move(grip.x - 300, grip.y + 5, { steps: 8 });
  await page.keyboard.press('Escape');
  await page.mouse.up();
  await options.click();
  await expect(page.getByRole('radio', { name: 'Name' })).toHaveAttribute('aria-checked', 'true');
  await page.keyboard.press('Escape');

  await dragOnto(page, 'web-1', 'imported');
  await expect.poll(() => cardOrder(page)).toEqual(['api-1', 'web-1', 'imported']);
  await options.click();
  await expect(page.getByRole('radio', { name: 'Custom' })).toHaveAttribute('aria-checked', 'true');
});

test('the grip moves a card with the keyboard, within its section when grouped', async ({ page }) => {
  await boot(page);
  const grip = page.getByRole('button', { name: 'Move web-1' });
  await grip.focus();
  await page.keyboard.press('ArrowRight');
  await expect.poll(() => cardOrder(page)).toEqual(['imported', 'web-1', 'api-1']);
  await expect(grip).toBeFocused();
  await expect(page.locator('main [aria-live="polite"]')).toHaveText('web-1 moved to position 2 of 3');
  await page.keyboard.press('End');
  await expect.poll(() => cardOrder(page)).toEqual(['imported', 'api-1', 'web-1']);
  await page.keyboard.press('Home');
  await expect.poll(() => cardOrder(page)).toEqual(['web-1', 'imported', 'api-1']);
  await expect(grip).toBeFocused();

  // When grouped, prod contains web-1 and api-1: End sends web-1 to the end of prod only. The
  // regroup rebuilds the cards yet keeps focus on the same grip.
  await page.keyboard.press('g');
  await expect.poll(() => cardOrder(page)).toEqual(['web-1', 'api-1', 'imported']);
  await expect(page.getByRole('button', { name: 'Move web-1' })).toBeFocused();
  await page.keyboard.press('End');
  await expect.poll(() => cardOrder(page)).toEqual(['api-1', 'web-1', 'imported']);
  await expect(page.locator('main [aria-live="polite"]')).toHaveText('web-1 moved to position 2 of 2');

  // Dragging into another section falls outside the run, so nothing happens.
  await dragOnto(page, 'web-1', 'imported');
  await expect.poll(() => cardOrder(page)).toEqual(['api-1', 'web-1', 'imported']);
});

test('holding a drag past the bottom edge scrolls and drops at the end', async ({ page }) => {
  await page.setViewportSize({ width: 600, height: 560 });
  await boot(page);
  await page.getByText('web-1', { exact: true }).hover();
  const grip = await page.getByRole('button', { name: 'Move web-1' }).boundingBox();
  if (!grip) throw new Error('grip not on screen');
  await page.mouse.move(grip.x + 5, grip.y + 5);
  await page.mouse.down();
  // The last row at the very bottom of the window lies below the scrolling grid.
  await page.mouse.move(grip.x + 5, 559, { steps: 10 });
  const marker = page.locator('.pointer-events-none.fixed.bg-accent');
  await expect(marker).toBeVisible();
  // Allow the auto-scroll to reach the end of the grid.
  const scrolled = () =>
    page.evaluate(() => {
      let p = document.querySelector('[data-cards]')?.parentElement;
      while (p && !/auto|scroll/.test(getComputedStyle(p).overflowY)) p = p.parentElement;
      return p?.scrollTop ?? 0;
    });
  await expect
    .poll(async () => {
      const before = await scrolled();
      await page.waitForTimeout(150);
      return before > 0 && (await scrolled()) === before;
    })
    .toBe(true);
  await page.mouse.up();
  await expect.poll(() => cardOrder(page)).toEqual(['imported', 'api-1', 'web-1']);
});

test('same-named hosts keep their places while a drag starts', async ({ page }) => {
  const twin = HOSTS[1];
  await boot(page, [
    { ...twin, name: 'dup', hostname: 'dup-a.example.com' },
    { ...twin, name: 'x', hostname: 'x.example.com' },
    { ...twin, name: 'dup', hostname: 'dup-b.example.com' }
  ]);
  const addresses = () =>
    page.getByText(/^root@.*:22$/).evaluateAll((els) => els.map((el) => el.textContent?.trim()));
  const before = ['root@dup-a.example.com:22', 'root@x.example.com:22', 'root@dup-b.example.com:22'];
  await expect.poll(addresses).toEqual(before);

  await page.getByText('x', { exact: true }).hover();
  const grip = await page.getByRole('button', { name: 'Move x' }).boundingBox();
  if (!grip) throw new Error('grip not on screen');
  await page.mouse.move(grip.x + 5, grip.y + 5);
  await page.mouse.down();
  await page.mouse.move(grip.x + 15, grip.y + 5, { steps: 3 });
  await expect(page.locator('[data-card].z-20')).toHaveCount(1);
  expect(await addresses()).toEqual(before);
  await page.keyboard.press('Escape');
  await page.mouse.up();
  await expect.poll(addresses).toEqual(before);
});

test('moving one of two same-named hosts moves just that card', async ({ page }) => {
  const twin = HOSTS[1];
  await boot(page, [
    { ...twin, name: 'dup', hostname: 'dup-a.example.com', tags: ['web'] },
    { ...twin, name: 'x', hostname: 'x.example.com', tags: ['web'] },
    { ...twin, name: 'dup', hostname: 'dup-b.example.com', tags: ['web'] },
    { ...twin, name: 'y', hostname: 'y.example.com' },
    { ...twin, name: 'dup', hostname: 'dup-c.example.com' }
  ]);
  const addresses = () =>
    page
      .getByText(/^root@.*:22$/)
      .evaluateAll((els) =>
        els.map((el) => el.textContent?.trim().replace(/^root@|\.example\.com:22$/g, ''))
      );
  const card = (hostname: string) => page.locator('[data-card]', { hasText: hostname });

  // Move dup-b by dragging it onto the left half of dup-a.
  await card('dup-b.example.com').hover();
  const grip = await card('dup-b.example.com').getByRole('button', { name: 'Move dup' }).boundingBox();
  const target = await card('dup-a.example.com').boundingBox();
  if (!grip || !target) throw new Error('card not on screen');
  await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2);
  await page.mouse.down();
  await page.mouse.move(target.x + 2, target.y + target.height / 2, { steps: 12 });
  await page.mouse.up();
  await expect.poll(addresses).toEqual(['dup-b', 'dup-a', 'x', 'y', 'dup-c']);

  // When grouped, moving the untagged dup leaves its namesakes under web in their places.
  await page.keyboard.press('g');
  await card('dup-c.example.com').getByRole('button', { name: 'Move dup' }).focus();
  await page.keyboard.press('Home');
  await expect.poll(addresses).toEqual(['dup-b', 'dup-a', 'x', 'dup-c', 'y']);

  await page.reload();
  await expect.poll(addresses).toEqual(['dup-b', 'dup-a', 'x', 'dup-c', 'y']);
});

test('rejects a new host whose name already exists', async ({ page }) => {
  await boot(page);

  await page.getByRole('button', { name: 'Add host' }).click();
  const editor = page.getByRole('dialog', { name: 'Add host' });
  await editor.getByLabel('Name', { exact: true }).fill('web-1');
  await editor.getByLabel('Hostname / IP').fill('dupe.example.com');
  await editor.getByRole('button', { name: 'Add host' }).click();

  // Instead of overwriting the existing host, the editor remains open with an inline error.
  await expect(editor).toBeVisible();
  await expect(editor.getByText('A host named "web-1" already exists')).toBeVisible();
});
