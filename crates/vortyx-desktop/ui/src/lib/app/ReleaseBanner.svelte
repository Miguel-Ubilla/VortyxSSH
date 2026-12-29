<script lang="ts">
  // Update banner. It sits above the status bar whenever an update is available —
  // whether from the startup `release-available` event or a manual check. The primary
  // action downloads, verifies, installs and restarts the app through `applyRelease`;
  // Skip saves the version in the shared config so it is not offered again.
  import { Icon } from '#lib/ui/index.ts';
  import { pendingRelease, hideReleaseNotice } from '#lib/app/release.ts';
  import { installRelease, getUpdatePrefs, setUpdatePrefs } from '#lib/backend/gateway.ts';
  import { openInBrowser } from '#lib/backend/browser.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';

  const message = (e: unknown): string => (e instanceof Error ? e.message : String(e));
  let busy = $state(false);
  let applying = $state(false);

  async function install(): Promise<void> {
    busy = true;
    applying = true;
    try {
      await installRelease();
    } catch (e) {
      faultBanner.set(message(e));
    } finally {
      busy = false;
      applying = false;
    }
  }

  async function showReleasePage(url: string): Promise<void> {
    try {
      await openInBrowser(url);
    } catch (e) {
      faultBanner.set(message(e));
    }
  }

  // Save the skip on top of the current config, keeping `check_on_startup` intact.
  async function skip(version: string): Promise<void> {
    busy = true;
    try {
      const config = await getUpdatePrefs();
      await setUpdatePrefs({ ...config, skipVersion: version });
      hideReleaseNotice();
    } catch (e) {
      faultBanner.set(message(e));
    } finally {
      busy = false;
    }
  }

  const action =
    'rounded-sm px-3 py-1.5 text-sm transition disabled:opacity-50 focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus';
</script>

{#if $pendingRelease}
  {const info = $derived($pendingRelease)}
  <div class="pointer-events-none fixed inset-x-0 bottom-14 z-40 flex justify-center px-4">
    <div
      class="pointer-events-auto relative flex w-full max-w-xl items-center gap-3 overflow-hidden rounded-sm border border-line bg-surface-raised px-4 py-3 shadow-soft"
      role="status"
    >
      {#if applying}
        <div class="absolute inset-x-0 bottom-0 h-0.5 bg-surface-inset">
          <div class="h-full w-1/3 animate-pulse rounded-sm bg-accent"></div>
        </div>
      {/if}
      <span class="shrink-0 text-muted"><Icon name="download" size={18} /></span>
      <div class="min-w-0">
        <p class="text-sm font-medium">{$tr('update.available', { version: info.version })}</p>
        <p class="truncate text-xs text-muted">
          <button
            type="button"
            class="underline decoration-dotted underline-offset-2 hover:text-fg"
            onclick={() => showReleasePage(info.url)}
          >
            {$tr('update.subtitle')}
          </button>
        </p>
      </div>
      <div class="ml-auto flex shrink-0 items-center gap-1.5">
        <button
          type="button"
          class="{action} bg-accent text-accent-fg hover:opacity-90"
          disabled={busy}
          onclick={install}
        >
          {applying ? $tr('update.installing') : $tr('update.download')}
        </button>
        <button
          type="button"
          class="{action} text-muted hover:bg-surface-inset hover:text-fg"
          disabled={busy}
          onclick={() => skip(info.version)}
        >
          {$tr('update.skip')}
        </button>
        <button
          type="button"
          class="grid h-8 w-8 place-items-center rounded-sm text-muted transition hover:bg-surface-inset hover:text-fg focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus"
          title={$tr('update.dismiss')}
          aria-label={$tr('update.dismiss')}
          disabled={busy}
          onclick={hideReleaseNotice}
        >
          <Icon name="close" size={15} />
        </button>
      </div>
    </div>
  </div>
{/if}
