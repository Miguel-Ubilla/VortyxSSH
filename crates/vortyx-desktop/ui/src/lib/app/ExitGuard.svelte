<script lang="ts">
  // Prompts before a quit interrupts live work (exitGuard.ts). Cancel keeps the focus, so
  // an accidental Enter or a key aimed at the terminal never quits.
  import Modal from '#lib/ui/DialogShell.svelte';
  import { quitGuard, quitDialog } from '#lib/app/exitGuard.ts';
  import { trayAvailability } from '#lib/features/preferences/trayMode.ts';
  import { activeTarget } from '#lib/app/activeTarget.ts';
  import { onMacOS } from '#lib/shared/runtimeOs.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';

  let { summary }: { summary: string } = $props();

  let skipFuturePrompts = $state(false);
  let exiting = $state(false);
  let stayButton = $state<HTMLButtonElement>();

  // `autofocus` gives way to whatever has the focus, frequently a live terminal.
  $effect(() => stayButton?.focus());

  function cancel(): void {
    quitDialog.set(null);
  }

  function stayRunning(): void {
    cancel();
    activeTarget.selectSettings();
  }

  async function quit(): Promise<void> {
    exiting = true;
    try {
      if (skipFuturePrompts) await quitGuard.set(false);
      const { getCurrentWindow } = await import('@tauri-apps/api/window');
      await getCurrentWindow().destroy();
    } catch {
      exiting = false;
    }
  }

  const button =
    'inline-flex items-center justify-center rounded-sm px-7 py-2.5 text-sm font-medium transition ' +
    'focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus disabled:opacity-50';
</script>

<Modal label={$tr('quit.title')} onClose={cancel}>
  <div class="space-y-3 px-5 py-4">
    <h2 class="text-sm font-semibold">{$tr('quit.title')}</h2>
    <p class="text-sm text-muted">{$tr('quit.willClose', { summary })}</p>
    <label class="flex items-center gap-2 text-sm text-muted">
      <input type="checkbox" class="accent-accent" bind:checked={skipFuturePrompts} />
      {$tr('quit.dontAsk')}
    </label>
    {#if $trayAvailability.available}
      <button
        type="button"
        class="text-left text-sm text-fg underline underline-offset-2 hover:text-muted focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus"
        onclick={stayRunning}
      >
        {onMacOS ? $tr('quit.keepMenuBar') : $tr('quit.keepTray')}
      </button>
    {/if}
    <div class="flex justify-end gap-2 pt-1">
      <button
        bind:this={stayButton}
        type="button"
        class="{button} text-muted hover:bg-surface-inset hover:text-fg"
        onclick={cancel}
      >
        {$tr('common.cancel')}
      </button>
      <button
        type="button"
        class="{button} bg-status-crit text-bg hover:opacity-90 active:scale-[0.98]"
        disabled={exiting}
        onclick={quit}
      >
        {$tr('quit.quit')}
      </button>
    </div>
  </div>
</Modal>
