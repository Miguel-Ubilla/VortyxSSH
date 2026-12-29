import { expect, test, type Page } from '@playwright/test';

// Vertical slice for terminal streaming. The e2e suite runs on the static SPA with
// Tauri missing, hence `__TAURI_INTERNALS__` is stubbed at the boundary. The stub
// understands channels: `shell_attach` grabs the output Channel of each session and sends
// a prompt through it (showing that raw output renders); `shell_send` answers with a canned
// line on Enter (showing that input makes the round trip). The host-first path (the `sh` of
// a Dashboard card, with no picker) is the essential flow that the stage demands.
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
    name: 'db-1',
    hostname: 'db-1.example.com',
    user: 'root',
    port: 22,
    tags: [],
    source: 'manual',
    hasKey: false,
    localForwards: [],
    tunnelAutostart: false,
    forwardAgent: false
  }
];

async function boot(page: Page): Promise<void> {
  await page.addInitScript(
    ({ hosts }) => {
      let cbid = 0;
      const win = window as unknown as Record<string, unknown>;
      const listeners: Record<string, number[]> = {};
      // Outgoing index kept per channel — the real Channel enforces the message order.
      const chIndex: Record<number, number> = {};
      // Maps a backend session id to its output channel id, letting shell_send echo.
      const sessionChannel: Record<number, number> = {};
      let nextSession = 0;

      function sendToChannel(chId: number, text: string): void {
        const cb = win[`__cb${chId}`] as ((m: unknown) => void) | undefined;
        const index = chIndex[chId] ?? 0;
        chIndex[chId] = index + 1;
        // The raw path hands over an ArrayBuffer; this copies that so xterm's Uint8Array wrap works.
        cb?.({ message: new TextEncoder().encode(text).buffer, index });
      }

      function fireEvent(event: string, payload: unknown): void {
        for (const id of listeners[event] ?? []) {
          const cb = win[`__cb${id}`] as ((e: unknown) => void) | undefined;
          cb?.({ event, id, payload });
        }
      }
      // Allows a test to simulate the remote shell exiting, for a given backend session id.
      win.__fireTerminalExited = (sessionId: number, hadOutput: boolean) =>
        fireEvent('shell-ended', { sessionId, hadOutput });
      // ...and the output that the backend streams to it (the end line, a late chunk); it
      // gives `false` as long as the session is not open yet.
      win.__sendOutput = (sessionId: number, text: string) => {
        const chId = sessionChannel[sessionId];
        if (chId == null) return false;
        sendToChannel(chId, text);
        return true;
      };

      (win as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
        invoke: (cmd: string, args: Record<string, unknown>) => {
          switch (cmd) {
            case 'fetch_inventory':
              return Promise.resolve(hosts);
            case 'list_recipes':
              return Promise.resolve(win.__recipes ?? []);
            case 'rescan_inventory':
              return Promise.resolve(null);
            case 'shell_attach': {
              const chId = (args.onOutput as { id: number }).id;
              const sid = ++nextSession;
              sessionChannel[sid] = chId;
              const open = (): number => {
                // A shell prompt shows that the streamed output renders and switches the status to connected.
                if (!win.__silent) setTimeout(() => sendToChannel(chId, 'vtx-ready> '), 0);
                return sid;
              };
              // A test may delay the open, the way a slow connect does, until __release is called.
              if (win.__holdOpen) return new Promise((resolve) => (win.__release = () => resolve(open())));
              return Promise.resolve(open());
            }
            case 'shell_send': {
              const { sessionId, data } = args as { sessionId: number; data: number[] };
              // Each byte that the shell would receive, for tests that check what a key sent.
              ((win.__writes ??= []) as number[][]).push(data);
              const chId = sessionChannel[sessionId];
              // Reply with a canned result when Enter (\r == 13) arrives, so the output can be asserted.
              if (chId != null && data.includes(13)) {
                setTimeout(() => sendToChannel(chId, '\r\nRESULT-OK\r\n'), 0);
              }
              return Promise.resolve(null);
            }
            case 'shell_paste':
              win.__pasted = ((win.__pasted as number | undefined) ?? 0) + 1;
              return Promise.resolve(null);
            case 'shell_resize':
              win.__resizes = ((win.__resizes as number | undefined) ?? 0) + 1;
              return Promise.resolve(null);
            case 'shell_detach':
              return Promise.resolve(null);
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
        },
        unregisterCallback: (id: number) => {
          delete win[`__cb${id}`];
        }
      };
    },
    { hosts: HOSTS }
  );

  await page.goto('/');
  // The total in the status bar confirms that the app booted and `fetch_inventory` resolved.
  await expect(page.getByText('2 hosts')).toBeVisible();
}

test('host-first: spawn a terminal from a card, run a command, see output, then close', async ({ page }) => {
  await boot(page);

  // Spawn from the host first — the `sh` of a Dashboard card, without a picker.
  await page.getByTitle('sh on web-1').click();

  // The tab row shows up and the terminal renders the prompt that was streamed.
  await expect(page.getByRole('tab', { name: 'web-1 · terminal', exact: true })).toBeVisible();
  await expect(page.locator('.xterm')).toBeVisible();
  await expect(page.locator('.xterm-rows')).toContainText('vtx-ready');

  // Execute a command: focus the terminal input, type, press Enter -> the canned output streams back.
  await page.locator('.xterm-helper-textarea').focus();
  await page.keyboard.type('hi');
  await page.keyboard.press('Enter');
  await expect(page.locator('.xterm-rows')).toContainText('RESULT-OK');

  // Closing the tab dismantles the terminal.
  await page.getByRole('button', { name: 'Close web-1' }).click();
  await expect(page.locator('.xterm')).toHaveCount(0);
  await expect(page.getByRole('tab', { name: 'web-1 · terminal', exact: true })).toHaveCount(0);
});

test('action-first: the Terminal spawner opens the host picker, then a live terminal', async ({ page }) => {
  await boot(page);

  // Spawn from the action first — the Terminal spawner in the sidebar opens the host picker.
  await page.getByRole('button', { name: 'Terminal', exact: true }).click();
  await page.getByRole('dialog').getByText('web-1', { exact: true }).click();

  await expect(page.getByRole('tab', { name: 'web-1 · terminal', exact: true })).toBeVisible();
  await expect(page.locator('.xterm-rows')).toContainText('vtx-ready');
});

test('dismissing the host picker hands the keyboard back to the terminal', async ({ page }) => {
  await boot(page);
  await page.getByTitle('sh on web-1').click();
  await expect(page.locator('.xterm-rows')).toContainText('vtx-ready');
  await expect(page.locator('.xterm-helper-textarea')).toBeFocused();

  await page.getByRole('button', { name: 'SFTP', exact: true }).click();
  await expect(page.getByRole('dialog', { name: 'Pick a host' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(page.locator('.xterm-helper-textarea')).toBeFocused();

  // Clicking on the tab that is active already also moves the keyboard to it.
  await page.getByRole('tab', { name: 'web-1 · terminal', exact: true }).click();
  await expect(page.locator('.xterm-helper-textarea')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(page.locator('.xterm-rows')).toContainText('RESULT-OK');
});

test('a terminal that opens under the palette leaves the keyboard to it', async ({ page }) => {
  await boot(page);
  await page.evaluate(() => ((window as unknown as Record<string, unknown>).__holdOpen = true));
  await page.getByTitle('sh on web-1').click();
  await page.getByTitle('Command palette (⌘K)').click();
  const query = page.getByRole('dialog', { name: 'Command palette' }).getByRole('textbox');
  await expect(query).toBeFocused();

  await page.evaluate(() => (window as unknown as { __release: () => void }).__release());
  await expect(page.locator('.xterm-rows')).toContainText('vtx-ready');
  // Two frames are awaited so that the terminal's own focus pass has taken place.
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));

  await page.keyboard.type('db');
  await expect(query).toBeFocused();
  await expect(query).toHaveValue('db');
  expect(await page.evaluate(() => (window as unknown as { __writes?: unknown }).__writes)).toBeUndefined();
});

test('toggling the theme re-themes a live terminal', async ({ page }) => {
  await boot(page);
  await page.getByTitle('sh on web-1').click();
  await expect(page.locator('.xterm-rows')).toContainText('vtx-ready');

  // xterm paints its scrollable viewport inline using theme.background; we look for that
  // element's computed colour instead of assuming a class (this holds across versions).
  const paintedBg = () =>
    page.evaluate(() => {
      const root = document.querySelector('.xterm');
      const els = root ? Array.from(root.querySelectorAll<HTMLElement>('*')) : [];
      const painted = els.find((el) => el.style.backgroundColor);
      return painted ? getComputedStyle(painted).backgroundColor : '';
    });

  // The app is dark by default → the dark surface (#212121).
  await expect.poll(paintedBg).toBe('rgb(33, 33, 33)');

  // Main guard against theme regressions: toggling the store re-themes the OPEN terminal.
  await page.getByTitle('Switch to light theme').click();
  await expect.poll(paintedBg).toBe('rgb(255, 255, 255)');
});

type ExitStub = {
  __fireTerminalExited: (id: number, hadOutput: boolean) => void;
  __sendOutput: (id: number, text: string) => boolean;
  __resizes?: number;
};

const fireExited = (page: Page, id: number, hadOutput: boolean) =>
  page.evaluate(
    ([id, hadOutput]) => {
      (window as unknown as ExitStub).__fireTerminalExited(id, hadOutput);
    },
    [id, hadOutput] as const
  );
const sendOutput = (page: Page, id: number, text: string) =>
  page.evaluate(([id, text]) => (window as unknown as ExitStub).__sendOutput(id, text), [id, text] as const);
const resizes = (page: Page) => page.evaluate(() => (window as unknown as ExitStub).__resizes ?? 0);
const terminalTab = (page: Page) => page.getByRole('tab', { name: 'web-1 · terminal', exact: true });

// Text the backend writes beneath the last output of a session once it ends.
const END_LINE =
  '\r\n\x1b[2m[Connection closed. Press Enter to close this tab.]\x1b[0m\x1b[?25l\x1b[?9;1000;1002;1003l';

test('a remote exit before any output (shell-ended) tears the tab down', async ({ page }) => {
  await boot(page);
  await page.getByTitle('sh on web-1').click();
  await expect(terminalTab(page)).toBeVisible();
  await expect(page.locator('.xterm')).toBeVisible();

  // The connection failed: for session id 1 the backend emits shell-ended, with no output.
  await fireExited(page, 1, false);

  await expect(terminalTab(page)).toHaveCount(0);
  await expect(page.locator('.xterm')).toHaveCount(0);
});

// A server that rejects the shell explains why, and then ends the session. The tab
// leaves that message on screen until the user closes it.
test('a remote exit after output keeps the tab, takes no input, and Enter closes it', async ({ page }) => {
  await bootWithClipboard(page);
  // The session additionally left mouse reporting enabled, as htop or tmux would if cut off.
  await sendOutput(page, 1, '\x1b[?1000h\r\nPermission denied, please try again.');
  await sendOutput(page, 1, END_LINE);
  await fireExited(page, 1, true);

  await expect(page.locator('.xterm-rows')).toContainText('Permission denied, please try again.');
  await expect(page.locator('.xterm-rows')).toContainText('Press Enter to close this tab.');
  await expect(terminalTab(page).locator('[role="img"]')).toHaveAttribute('aria-label', 'off');

  // Nothing gets to the ended session: neither keys, ^C, a paste, nor a resize.
  await page.locator('.xterm-helper-textarea').focus();
  await page.keyboard.type('ls');
  await page.keyboard.press('Control+C');
  await page.locator('.xterm-helper-textarea').evaluate((el) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData('text/plain', 'uptime');
    el.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }));
  });
  const before = await resizes(page);
  await page.setViewportSize({ width: 900, height: 640 });
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  expect(await resizes(page)).toBe(before);
  expect(await writes(page)).toEqual([]);

  // Whatever the screen displays can still be copied.
  await selectPrompt(page);
  await page.keyboard.press('Control+Shift+C');
  await expect.poll(() => copied(page)).toEqual(['vtx-ready>']);

  // Tab leaves the keyboard on the terminal, hence Enter still closes the tab.
  await page.keyboard.press('Tab');
  await expect(page.locator('.xterm-helper-textarea')).toBeFocused();
  await page.keyboard.press('Shift+Tab');
  await expect(page.locator('.xterm-helper-textarea')).toBeFocused();

  await page.keyboard.press('Enter');
  await expect(terminalTab(page)).toHaveCount(0);
  await expect(page.locator('.xterm')).toHaveCount(0);
  expect(await writes(page)).toEqual([]);
});

// A big chunk goes through the IPC asynchronously, so the first output may arrive after the
// exit event: it renders anyway, and the tab does not come back to life.
test('output arriving after the exit renders without reviving the tab; Esc closes it', async ({ page }) => {
  await page.addInitScript(() => {
    (window as unknown as { __silent: boolean }).__silent = true;
  });
  await boot(page);
  await page.getByTitle('sh on web-1').click();
  await expect(terminalTab(page)).toBeVisible();

  await fireExited(page, 1, true);
  await expect.poll(() => sendOutput(page, 1, 'Permission denied, please try again.')).toBe(true);

  await expect(page.locator('.xterm-rows')).toContainText('Permission denied, please try again.');
  await expect(terminalTab(page).locator('[role="img"]')).toHaveAttribute('aria-label', 'off');

  await page.locator('.xterm-helper-textarea').focus();
  await page.keyboard.press('Escape');
  await expect(terminalTab(page)).toHaveCount(0);
  expect(await writes(page)).toEqual([]);
});

// On Windows and Linux, copying is done with Ctrl+Shift+C. The Desktop Chrome device reports
// a Windows user agent, so this is the route those platforms follow; the clipboard is stubbed
// at the boundary just like the IPC, which also keeps parallel runs separate.
async function bootWithClipboard(page: Page): Promise<void> {
  await page.addInitScript(() => {
    const win = window as unknown as { __copied: string[] };
    win.__copied = [];
    navigator.clipboard.writeText = (text: string) => {
      win.__copied.push(text);
      return Promise.resolve();
    };
  });
  await boot(page);
  await page.getByTitle('sh on web-1').click();
  await expect(page.locator('.xterm-rows')).toContainText('vtx-ready');
}

const copied = (page: Page) => page.evaluate(() => (window as unknown as { __copied: string[] }).__copied);
const writes = (page: Page) =>
  page.evaluate(() => (window as unknown as { __writes?: number[][] }).__writes ?? []);

/** Double-clicks the first word in the first row, the way a user would select it. */
async function selectPrompt(page: Page): Promise<void> {
  const row = (await page.locator('.xterm-rows > div').first().boundingBox())!;
  await page.mouse.dblclick(row.x + 20, row.y + row.height / 2);
}

test('Ctrl+Shift+C copies the selection and sends the shell nothing', async ({ page }) => {
  await bootWithClipboard(page);
  await selectPrompt(page);

  await page.keyboard.press('Control+Shift+C');
  await expect.poll(() => copied(page)).toEqual(['vtx-ready>']);
  expect(await writes(page)).toEqual([]);

  // A plain Ctrl+C remains the interrupt, with or without a selection.
  await page.keyboard.press('Control+C');
  await expect.poll(() => writes(page)).toEqual([[3]]);
  expect(await copied(page)).toEqual(['vtx-ready>']);

  // Ctrl+Shift+V is the paste of the webview itself; xterm must not convert it into ^V or a V.
  await page.keyboard.press('Control+Shift+V');
  expect(await writes(page)).toEqual([[3]]);
});

test('Ctrl+Shift+C with nothing selected copies nothing', async ({ page }) => {
  await bootWithClipboard(page);
  await page.locator('.xterm-helper-textarea').focus();

  await page.keyboard.press('Control+Shift+C');
  expect(await copied(page)).toEqual([]);
  expect(await writes(page)).toEqual([]);
});

test('Ctrl+Shift+S toggles streamer mode and sends the shell no ^S', async ({ page }) => {
  await bootWithClipboard(page);
  await page.locator('.xterm-helper-textarea').focus();

  await page.keyboard.press('Control+Shift+S');
  await expect.poll(() => page.evaluate(() => localStorage.getItem('vtx-streamer-mode'))).toBe('true');
  expect(await writes(page)).toEqual([]);
});

// With a Russian layout, WebKitGTK reports keyCode 0 for letter keys, and that is also
// what a synthetic keydown carries unless instructed otherwise — so this is the key event
// that xterm receives there: lacking the fallback, Ctrl+C would send nothing whatsoever.
test('under a non-Latin layout Ctrl+C still interrupts and Ctrl+Shift+V still pastes', async ({ page }) => {
  await bootWithClipboard(page);
  const press = (code: string, shiftKey: boolean, keyCode = 0) =>
    page.locator('.xterm-helper-textarea').evaluate(
      (el, init) => {
        el.dispatchEvent(new KeyboardEvent('keydown', { ...init, ctrlKey: true, bubbles: true }));
      },
      { key: '\u0441', code, shiftKey, keyCode }
    );

  await press('KeyC', false);
  await expect.poll(() => writes(page)).toEqual([[3]]);

  // When the webview does report the key (WebView2 with the same layout), xterm
  // itself sends ^C and the fallback keeps out of it: a single ^C, not two.
  await press('KeyC', false, 67);
  await expect.poll(() => writes(page)).toEqual([[3], [3]]);

  await press('KeyV', true);
  await expect.poll(() => page.evaluate(() => (window as unknown as { __pasted?: number }).__pasted)).toBe(1);
  expect(await writes(page)).toEqual([[3], [3]]);
});

test.describe('on macOS', () => {
  test.use({
    userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)'
  });

  test('Ctrl+Shift+C is left alone — Cmd+C copies there', async ({ page }) => {
    await bootWithClipboard(page);
    await selectPrompt(page);

    await page.keyboard.press('Control+Shift+C');
    expect(await copied(page)).toEqual([]);
  });
});

// --- Snippets inserted from the terminal's context menu ---

const SNIPPETS = [
  { name: 'disk-usage', command: 'df -h', scope: 'global' },
  { name: 'restart', command: 'systemctl restart {{service}} --now', scope: 'global', params: ['service'] },
  { name: 'web-only', command: 'tail -f /var/log/nginx/error.log', scope: 'host', host: 'web-1' },
  { name: 'db-only', command: 'psql -l', scope: 'host', host: 'db-1' }
];

const sentText = async (page: Page) =>
  (await writes(page)).map((chunk) => String.fromCharCode(...chunk)).join('');

async function bootWithSnippets(page: Page): Promise<void> {
  await page.addInitScript((snippets) => {
    (window as unknown as { __recipes: unknown }).__recipes = snippets;
  }, SNIPPETS);
  await boot(page);
  await page.getByTitle('sh on web-1').click();
  await expect(page.locator('.xterm-rows')).toContainText('vtx-ready');
}

const terminalMenu = (page: Page) => page.getByRole('menu', { name: 'Terminal actions' });
const snippetsMenu = (page: Page) => page.getByRole('menu', { name: 'Snippets' });

/** Right-click on the terminal, then open the Snippets submenu. */
async function openSnippets(page: Page): Promise<void> {
  await page.locator('.xterm-screen').click({ button: 'right' });
  await terminalMenu(page).getByRole('menuitem', { name: 'Snippets' }).click();
  await expect(snippetsMenu(page)).toBeVisible();
}

test('right-click on the terminal keeps Copy and Paste and adds a Snippets item with a submenu', async ({
  page
}) => {
  await bootWithSnippets(page);
  await page.locator('.xterm-screen').click({ button: 'right' });

  const menu = terminalMenu(page);
  await expect(menu).toBeVisible();
  await expect(menu.getByRole('menuitem')).toHaveText(['Copy', 'Paste', 'Snippets']);
  // Nothing is selected, so there is nothing to copy; the first usable item has the focus.
  await expect(menu.getByRole('menuitem', { name: 'Copy' })).toBeDisabled();
  await expect(menu.getByRole('menuitem', { name: 'Paste' })).toBeFocused();
  // The submenu stays closed until the Snippets item is used.
  await expect(snippetsMenu(page)).toBeHidden();
  await expect(menu.getByRole('menuitem', { name: 'Snippets' })).toHaveAttribute('aria-haspopup', 'menu');
});

test('the Snippets submenu lists the snippets of this host, not those of another', async ({ page }) => {
  await bootWithSnippets(page);
  await openSnippets(page);

  // Global ones and those scoped to web-1; the one scoped to db-1 is never offered.
  await expect(snippetsMenu(page).getByRole('menuitem')).toHaveText(['disk-usage', 'restart', 'web-only']);
  await expect(snippetsMenu(page).getByRole('menuitem').first()).toBeFocused();
});

test('Copy in the menu copies the selection, and is enabled only with one', async ({ page }) => {
  await bootWithClipboard(page);
  await selectPrompt(page);
  await page.locator('.xterm-screen').click({ button: 'right' });

  const copy = terminalMenu(page).getByRole('menuitem', { name: 'Copy' });
  await expect(copy).toBeEnabled();
  await copy.click();
  await expect.poll(() => copied(page)).toEqual(['vtx-ready>']);
  // Copying sends the shell nothing, and the terminal gets the keyboard back.
  expect(await writes(page)).toEqual([]);
  await page.keyboard.type('a');
  await expect.poll(() => sentText(page)).toBe('a');
});

test.describe('Paste in the menu', () => {
  test('reads the clipboard directly on Windows and macOS, and writes it to the shell', async ({ page }) => {
    await page.addInitScript(() => {
      navigator.clipboard.readText = () => Promise.resolve('echo pasted');
    });
    await bootWithSnippets(page);
    await page.locator('.xterm-screen').click({ button: 'right' });
    await terminalMenu(page).getByRole('menuitem', { name: 'Paste' }).click();

    await expect.poll(() => sentText(page)).toBe('echo pasted');
    await expect(terminalMenu(page)).toBeHidden();
  });

  test.describe('on Linux', () => {
    test.use({ userAgent: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)' });

    test('asks the backend to paste into the focused terminal', async ({ page }) => {
      await bootWithSnippets(page);
      await page.locator('.xterm-screen').click({ button: 'right' });
      await terminalMenu(page).getByRole('menuitem', { name: 'Paste' }).click();

      await expect
        .poll(() => page.evaluate(() => (window as unknown as { __pasted?: number }).__pasted))
        .toBe(1);
      await expect(terminalMenu(page)).toBeHidden();
    });
  });
});

test('ArrowRight opens the submenu, ArrowLeft returns to the main menu', async ({ page }) => {
  await bootWithSnippets(page);
  await page.locator('.xterm-screen').click({ button: 'right' });
  await page.keyboard.press('ArrowDown'); // Paste -> Snippets
  await expect(terminalMenu(page).getByRole('menuitem', { name: 'Snippets' })).toBeFocused();
  await page.keyboard.press('ArrowRight');
  await expect(snippetsMenu(page)).toBeVisible();
  await expect(snippetsMenu(page).getByRole('menuitem').first()).toBeFocused();

  await page.keyboard.press('ArrowDown');
  await expect(snippetsMenu(page).getByRole('menuitem', { name: 'restart' })).toBeFocused();
  await page.keyboard.press('ArrowLeft');
  await expect(snippetsMenu(page)).toBeHidden();
  await expect(terminalMenu(page)).toBeVisible();
  await expect(terminalMenu(page).getByRole('menuitem', { name: 'Snippets' })).toBeFocused();
});

test('choosing a snippet writes it at the prompt without pressing Enter', async ({ page }) => {
  await bootWithSnippets(page);
  await openSnippets(page);
  await snippetsMenu(page).getByRole('menuitem', { name: 'disk-usage' }).click();

  await expect.poll(() => sentText(page)).toBe('df -h');
  // The whole menu is gone, nothing ran: no carriage return went out, no canned result came back.
  await expect(terminalMenu(page)).toBeHidden();
  expect(await sentText(page)).not.toContain('\r');
  await expect(page.locator('.xterm-rows')).not.toContainText('RESULT-OK');
  // The terminal has the keyboard again: the user can press Enter to run it.
  await page.keyboard.press('Enter');
  await expect(page.locator('.xterm-rows')).toContainText('RESULT-OK');
});

test('a snippet with parameters asks for them, then inserts the filled command', async ({ page }) => {
  await bootWithSnippets(page);
  await openSnippets(page);
  await snippetsMenu(page).getByRole('menuitem', { name: 'restart' }).click();

  const dialog = page.getByRole('dialog', { name: 'Parameters' });
  await expect(dialog).toBeVisible();
  const field = dialog.getByRole('textbox', { name: '{{service}}' });
  await expect(field).toBeFocused();
  await field.fill('nginx');
  await dialog.getByRole('button', { name: 'Insert' }).click();

  await expect(dialog).toHaveCount(0);
  await expect.poll(() => sentText(page)).toBe('systemctl restart nginx --now');
});

test('cancelling the parameter dialog inserts nothing and returns the keyboard', async ({ page }) => {
  await bootWithSnippets(page);
  await openSnippets(page);
  await snippetsMenu(page).getByRole('menuitem', { name: 'restart' }).click();
  await page.getByRole('dialog', { name: 'Parameters' }).getByRole('button', { name: 'Cancel' }).click();

  expect(await writes(page)).toEqual([]);
  await page.keyboard.type('ls');
  await expect.poll(() => sentText(page)).toBe('ls');
});

test('Escape closes the menu, sends nothing and the terminal keeps the keyboard', async ({ page }) => {
  await bootWithSnippets(page);
  await page.locator('.xterm-screen').click({ button: 'right' });
  await expect(terminalMenu(page)).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(terminalMenu(page)).toBeHidden();

  expect(await writes(page)).toEqual([]);
  await page.keyboard.type('x');
  await expect.poll(() => sentText(page)).toBe('x');
});

test('with no snippets the submenu says so instead of staying empty', async ({ page }) => {
  await boot(page);
  await page.getByTitle('sh on web-1').click();
  await expect(page.locator('.xterm-rows')).toContainText('vtx-ready');
  await openSnippets(page);

  await expect(snippetsMenu(page)).toContainText('No snippets for this host yet.');
});

test('the snippet goes to the terminal of the tab in front, not another one', async ({ page }) => {
  await bootWithSnippets(page);
  await page.getByRole('button', { name: 'Dashboard', exact: true }).click();
  await page.getByTitle('sh on db-1').click();
  await expect(page.getByRole('tab', { name: 'db-1 · terminal', exact: true })).toBeVisible();
  await expect(page.locator('.xterm-rows:visible')).toContainText('vtx-ready');

  await page.locator('.xterm-screen:visible').click({ button: 'right' });
  await terminalMenu(page).getByRole('menuitem', { name: 'Snippets' }).click();
  // db-1 has its own scoped snippet and not web-1's.
  await expect(snippetsMenu(page).getByRole('menuitem')).toHaveText(['disk-usage', 'restart', 'db-only']);
  await snippetsMenu(page).getByRole('menuitem', { name: 'db-only' }).click();
  await expect.poll(() => sentText(page)).toBe('psql -l');
});
