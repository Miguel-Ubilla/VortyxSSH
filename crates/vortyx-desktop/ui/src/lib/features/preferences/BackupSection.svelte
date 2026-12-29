<script lang="ts">
  // Export and import of the whole configuration as one JSON file. With a password the
  // file is encrypted (and only then does it carry saved passwords and private keys); on
  // import the file is read first, so its version can be compared and its password asked
  // for before anything is changed.
  import type { BackupPreviewPayload, BackupReportPayload } from '#lib/backend/contract.ts';
  import { Surface, Icon, Button } from '#lib/ui/index.ts';
  import Modal from '#lib/ui/DialogShell.svelte';
  import { tr } from '#lib/shared/lang/catalog.ts';
  import {
    chooseBackup,
    exportBackup,
    importBackup,
    inspectBackup,
    reloadInventory
  } from '#lib/backend/gateway.ts';
  import { reloadVaultKeys } from '#lib/features/vault/vaultKeys.ts';
  import { applyUiPrefs, collectUiPrefs } from '#lib/features/preferences/backupUi.ts';
  import {
    MIN_PASSWORD_CHARS,
    compatNotice,
    exportRequest,
    importBlocked,
    missingSections
  } from '#lib/features/preferences/backupFlow.ts';

  let { currentVersion }: { currentVersion: string | null } = $props();

  const message = (e: unknown): string => (e instanceof Error ? e.message : String(e));
  const field =
    'w-full rounded-sm border border-line bg-surface-inset px-3 py-2 text-sm text-fg placeholder:text-faint focus:border-accent focus:outline-none';
  const pill =
    'inline-flex shrink-0 items-center gap-1.5 rounded-sm border border-line-strong px-4 py-1.5 text-sm text-fg transition hover:bg-accent hover:text-accent-fg disabled:opacity-50 focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus';

  // ---- Export ----
  let exporting = $state(false);
  let protect = $state(true);
  let password = $state('');
  let confirm = $state('');
  let exportFault = $state<string | null>(null);
  let exportDone = $state<string | null>(null);
  let exportBusy = $state(false);

  function openExport(): void {
    protect = true;
    password = '';
    confirm = '';
    exportFault = null;
    exportDone = null;
    exporting = true;
  }

  function closeExport(): void {
    password = '';
    confirm = '';
    exporting = false;
  }

  async function submitExport(e: Event): Promise<void> {
    e.preventDefault();
    exportFault = null;
    const request = exportRequest(protect, password, confirm);
    if (!request.ok) {
      exportFault =
        request.error === 'short'
          ? $tr('backup.errShort', { min: MIN_PASSWORD_CHARS })
          : $tr('backup.errMismatch');
      return;
    }
    exportBusy = true;
    try {
      const path = await exportBackup(request.password, await collectUiPrefs());
      if (path) exportDone = path;
    } catch (err) {
      exportFault = message(err);
    } finally {
      exportBusy = false;
    }
  }

  // ---- Import ----
  let importPath = $state<string | null>(null);
  let importPassword = $state('');
  let preview = $state<BackupPreviewPayload | null>(null);
  let report = $state<BackupReportPayload | null>(null);
  let importFault = $state<string | null>(null);
  let importBusy = $state(false);
  let uiApplied = $state(0);

  let alertFault = $state<string | null>(null);

  async function openImport(): Promise<void> {
    alertFault = null;
    try {
      const path = await chooseBackup();
      if (!path) return;
      importPassword = '';
      preview = null;
      report = null;
      uiApplied = 0;
      importPath = path;
      await inspect();
    } catch (err) {
      // The dialog is not open yet (or the file could not be read), so the failure is
      // shown in the section itself.
      importPath = null;
      alertFault = message(err);
    }
  }

  async function inspect(): Promise<void> {
    if (!importPath) return;
    importBusy = true;
    importFault = null;
    try {
      preview = await inspectBackup(importPath, importPassword || null);
    } catch (err) {
      importFault = message(err);
    } finally {
      importBusy = false;
    }
  }

  async function runImport(): Promise<void> {
    if (!importPath) return;
    importBusy = true;
    importFault = null;
    try {
      report = await importBackup(importPath, importPassword || null);
      uiApplied = await applyUiPrefs(report.ui);
      await Promise.allSettled([reloadInventory(), reloadVaultKeys()]);
    } catch (err) {
      importFault = message(err);
    } finally {
      importBusy = false;
    }
  }

  function closeImport(): void {
    const reload = uiApplied > 0;
    importPath = null;
    importPassword = '';
    preview = null;
    report = null;
    // The interface preferences are read when the page loads, so a reload applies them.
    if (reload) location.reload();
  }

  const created = $derived.by(() => {
    if (!preview?.createdAt) return null;
    const date = new Date(preview.createdAt);
    return Number.isNaN(date.getTime()) ? null : date.toLocaleString();
  });
  const notice = $derived(preview ? compatNotice(preview) : null);
  const lacking = $derived(preview ? missingSections(preview.missing).map((k) => $tr(k)) : []);
  const awaitingPassword = $derived(
    preview?.state === 'passwordRequired' || preview?.state === 'wrongPassword'
  );
</script>

<Surface class="p-5">
  <h2 class="mb-3 text-sm font-semibold">{$tr('backup.title')}</h2>
  <div class="flex items-center justify-between gap-4">
    <p class="min-w-0 text-xs text-muted">{$tr('backup.hint')}</p>
    <div class="flex shrink-0 gap-2">
      <button type="button" class={pill} onclick={openExport}>
        <Icon name="upload" size={14} />
        {$tr('backup.export')}
      </button>
      <button type="button" class={pill} onclick={openImport}>
        <Icon name="download" size={14} />
        {$tr('backup.import')}
      </button>
    </div>
  </div>
  {#if alertFault}
    <p
      class="mt-3 rounded-sm border border-danger/40 bg-danger/10 px-3 py-2 text-xs text-danger"
      role="alert"
    >
      {alertFault}
    </p>
  {/if}
</Surface>

{#if exporting}
  <Modal label={$tr('backup.exportTitle')} onClose={closeExport}>
    <div class="px-5 py-4">
      <h2 class="mb-4 text-sm font-semibold text-fg">{$tr('backup.exportTitle')}</h2>
      {#if exportDone}
        <p class="select-text break-all text-sm text-muted">
          {$tr('backup.exported', { path: exportDone })}
        </p>
        <div class="flex justify-end pt-4">
          <Button variant="primary" onclick={closeExport}>{$tr('backup.done')}</Button>
        </div>
      {:else}
        <form class="space-y-4" onsubmit={submitExport}>
          <label class="flex items-start gap-3 text-sm">
            <input type="checkbox" bind:checked={protect} class="mt-1" />
            <span>
              {$tr('backup.protect')}
              <span class="block text-xs text-muted">
                {protect ? $tr('backup.protectHint') : $tr('backup.unprotectedHint')}
              </span>
            </span>
          </label>

          {#if protect}
            <label class="flex flex-col gap-1 text-xs font-medium text-muted">
              <span>{$tr('backup.password')}</span>
              <input
                type="password"
                bind:value={password}
                class={field}
                autocomplete="new-password"
                required
              />
            </label>
            <label class="flex flex-col gap-1 text-xs font-medium text-muted">
              <span>{$tr('backup.confirm')}</span>
              <input
                type="password"
                bind:value={confirm}
                class={field}
                autocomplete="new-password"
                required
              />
            </label>
          {/if}

          {#if exportFault}
            <p
              class="rounded-sm border border-danger/40 bg-danger/10 px-3 py-2 text-xs text-danger"
              role="alert"
            >
              {exportFault}
            </p>
          {/if}

          <div class="flex justify-end gap-2 pt-1">
            <Button variant="ghost" onclick={closeExport}>{$tr('common.cancel')}</Button>
            <Button variant="primary" type="submit" disabled={exportBusy}>
              {exportBusy ? $tr('common.saving') : $tr('backup.save')}
            </Button>
          </div>
        </form>
      {/if}
    </div>
  </Modal>
{/if}

{#if importPath}
  <Modal label={$tr('backup.importTitle')} onClose={closeImport}>
    <div class="space-y-4 px-5 py-4">
      <h2 class="text-sm font-semibold text-fg">{$tr('backup.importTitle')}</h2>
      <p class="select-text break-all font-mono text-xs text-faint" title={importPath}>{importPath}</p>

      {#if report}
        <p class="text-sm text-muted">
          {$tr('backup.imported', {
            hostsAdded: report.hostsAdded,
            hostsUpdated: report.hostsUpdated,
            snippetsAdded: report.snippetsAdded,
            snippetsUpdated: report.snippetsUpdated,
            keysAdded: report.keysAdded
          })}
        </p>
        {#if report.hostsWithoutKey > 0}
          <p class="text-xs text-status-warn">
            {$tr('backup.hostsWithoutKey', { count: report.hostsWithoutKey })}
          </p>
        {/if}
        <div class="flex justify-end pt-1">
          <Button variant="primary" onclick={closeImport}>{$tr('backup.done')}</Button>
        </div>
      {:else}
        {#if preview}
          <div class="space-y-1 text-xs text-muted">
            <p>
              {preview.appVersion
                ? $tr('backup.fileVersion', { version: preview.appVersion })
                : $tr('backup.fileVersionUnknown')}
              {#if created}· {$tr('backup.fileCreated', { date: created })}{/if}
            </p>
            {#if preview.encrypted}<p>{$tr('backup.encrypted')}</p>{/if}
          </div>

          {#if notice}
            <p
              class="rounded-sm border border-line-strong bg-surface-inset px-3 py-2 text-xs {preview.compat ===
                'newer' || preview.state === 'tooNew'
                ? 'text-status-warn'
                : 'text-muted'}"
              role="status"
            >
              {$tr(notice, { version: preview.appVersion, current: currentVersion ?? '?' })}
            </p>
          {/if}
        {/if}

        {#if awaitingPassword}
          <form
            class="space-y-3"
            onsubmit={(e) => {
              e.preventDefault();
              void inspect();
            }}
          >
            <p class="text-xs text-muted">
              {preview?.state === 'wrongPassword'
                ? $tr('backup.wrongPassword')
                : $tr('backup.passwordNeeded')}
            </p>
            <input
              type="password"
              bind:value={importPassword}
              class={field}
              aria-label={$tr('backup.password')}
              autocomplete="current-password"
              required
            />
            <div class="flex justify-end gap-2">
              <Button variant="ghost" onclick={closeImport}>{$tr('common.cancel')}</Button>
              <Button variant="primary" type="submit" disabled={importBusy}>{$tr('backup.unlock')}</Button>
            </div>
          </form>
        {:else if preview?.state === 'ready'}
          <div class="space-y-1 text-sm">
            <p>
              {$tr('backup.contents', {
                hosts: preview.hosts,
                snippets: preview.snippets,
                keys: preview.keys
              })}
            </p>
            {#if preview.hasSecrets}<p class="text-xs text-muted">{$tr('backup.hasSecrets')}</p>{/if}
            {#if lacking.length > 0}
              <p class="text-xs text-muted">{$tr('backup.missing', { sections: lacking.join(', ') })}</p>
            {/if}
            <p class="text-xs text-muted">{$tr('backup.merge')}</p>
          </div>
        {/if}

        {#if importFault}
          <p
            class="rounded-sm border border-danger/40 bg-danger/10 px-3 py-2 text-xs text-danger"
            role="alert"
          >
            {importFault}
          </p>
        {/if}

        {#if !awaitingPassword}
          <div class="flex justify-end gap-2 pt-1">
            <Button variant="ghost" onclick={closeImport}>{$tr('common.cancel')}</Button>
            {#if preview && !importBlocked(preview) && preview.state === 'ready'}
              <Button variant="primary" disabled={importBusy} onclick={runImport}>
                {importBusy ? $tr('common.saving') : $tr('backup.importNow')}
              </Button>
            {/if}
          </div>
        {/if}
      {/if}
    </div>
  </Modal>
{/if}
