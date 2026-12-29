<script lang="ts">
  // Blocking startup password prompt shown whenever the app lock is enabled.
  // Neither Escape nor clicking outside can dismiss it; the user can retry or quit.
  import Modal from '#lib/ui/DialogShell.svelte';
  import { Icon, Button } from '#lib/ui/index.ts';
  import { unlockApp, quitApp } from '#lib/backend/gateway.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';

  let { onUnlocked }: { onUnlocked: () => void } = $props();

  let password = $state('');
  let busy = $state(false);
  let error = $state<string | null>(null);
  let inputEl = $state<HTMLInputElement | null>(null);

  const focusInput = (el: HTMLInputElement): void => {
    inputEl = el;
    el.focus();
  };

  async function submit(e: Event): Promise<void> {
    e.preventDefault();
    if (!password || busy) return;
    busy = true;
    error = null;
    try {
      const ok = await unlockApp(password);
      if (ok) {
        password = '';
        onUnlocked();
      } else {
        error = $tr('lock.wrongPassword');
        password = '';
        inputEl?.focus();
      }
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  async function closeApplication(): Promise<void> {
    busy = true;
    try {
      await quitApp();
    } catch {
      busy = false;
    }
  }
</script>

<Modal label={$tr('lock.title')} onClose={() => {}} backdropCloses={false}>
  <div class="border-b border-line px-5 py-4">
    <div class="flex items-center gap-2.5">
      <span class="text-accent"><Icon name="key" size={18} /></span>
      <h2 class="text-base font-semibold tracking-tight">{$tr('lock.title')}</h2>
    </div>
    <p class="mt-1 text-sm text-muted">{$tr('lock.subtitle')}</p>
  </div>

  <form class="space-y-4 px-5 py-4" onsubmit={submit}>
    <div>
      <label class="sr-only" for="app-lock-password">{$tr('lock.placeholder')}</label>
      <input
        id="app-lock-password"
        {@attach focusInput}
        type="password"
        autocomplete="current-password"
        class="w-full rounded-sm border border-line bg-surface-inset px-3 py-2 text-sm text-fg placeholder:text-faint focus:border-accent focus:outline-none"
        placeholder={$tr('lock.placeholder')}
        disabled={busy}
        bind:value={password}
      />
      {#if error}
        <p class="mt-2 text-xs text-status-bad" role="alert">{error}</p>
      {/if}
    </div>

    <div class="flex items-center justify-end gap-2 pt-1">
      <Button variant="ghost" disabled={busy} onclick={closeApplication}>
        {$tr('lock.quit')}
      </Button>
      <Button variant="primary" type="submit" disabled={busy || !password}>
        {busy ? $tr('lock.unlocking') : $tr('lock.unlock')}
      </Button>
    </div>
  </form>
</Modal>
