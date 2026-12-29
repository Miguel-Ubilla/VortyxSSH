<script lang="ts">
  // Minimise / maximise / close buttons of the undecorated window. They show up only where the
  // app draws its own chrome; macOS retains its native traffic lights.
  import { Icon } from '#lib/ui/index.ts';
  import {
    drawsOwnControls,
    maximized,
    minimizeWindow,
    toggleMaximizeWindow,
    closeWindow
  } from '#lib/app/windowChrome.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';

  const run = (action: () => Promise<void>) => () =>
    action().catch((e) => faultBanner.set(e instanceof Error ? e.message : String(e)));

  const base =
    'grid h-full w-11 place-items-center text-muted transition-colors ' +
    'focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-focus';
</script>

{#if drawsOwnControls}
  <div class="flex h-full items-stretch border-s border-line">
    <button
      type="button"
      class="{base} hover:bg-selected hover:text-fg"
      title={$tr('window.minimize')}
      aria-label={$tr('window.minimize')}
      onclick={run(minimizeWindow)}
    >
      <Icon name="minimize" size={14} />
    </button>
    <button
      type="button"
      class="{base} hover:bg-selected hover:text-fg"
      title={$maximized ? $tr('window.restore') : $tr('window.maximize')}
      aria-label={$maximized ? $tr('window.restore') : $tr('window.maximize')}
      onclick={run(toggleMaximizeWindow)}
    >
      <Icon name={$maximized ? 'restore' : 'maximize'} size={13} />
    </button>
    <button
      type="button"
      class="{base} hover:bg-status-crit hover:text-accent-fg"
      title={$tr('window.close')}
      aria-label={$tr('window.close')}
      onclick={run(closeWindow)}
    >
      <Icon name="close" size={15} />
    </button>
  </div>
{/if}
