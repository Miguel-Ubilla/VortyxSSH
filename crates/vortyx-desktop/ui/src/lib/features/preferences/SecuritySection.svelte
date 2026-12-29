<script lang="ts">
  // Settings section to enable, change, or disable the startup password lock.
  import { onMount } from 'svelte';
  import { Surface, Button } from '#lib/ui/index.ts';
  import Modal from '#lib/ui/DialogShell.svelte';
  import { tr } from '#lib/shared/lang/catalog.ts';
  import { configureAppLock, getAppLockEnabled } from '#lib/backend/gateway.ts';
  import { faultBanner } from '#lib/app/faults.ts';

  const MIN_CHARS = 6;
  const message = (e: unknown): string => (e instanceof Error ? e.message : String(e));
  const field =
    'w-full rounded-sm border border-line bg-surface-inset px-3 py-2 text-sm text-fg placeholder:text-faint focus:border-accent focus:outline-none';
  const pill =
    'inline-flex shrink-0 items-center gap-1.5 rounded-sm border border-line-strong px-4 py-1.5 text-sm text-fg transition hover:bg-accent hover:text-accent-fg disabled:opacity-50 focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus';

  type Mode = 'enable' | 'change' | 'disable';

  let enabled = $state<boolean | null>(null);
  let modalMode = $state<Mode | null>(null);
  let currentPassword = $state('');
  let newPassword = $state('');
  let confirmPassword = $state('');
  let formError = $state<string | null>(null);
  let busy = $state(false);

  onMount(async () => {
    try {
      enabled = await getAppLockEnabled();
    } catch (e) {
      enabled = false;
      faultBanner.set(message(e));
    }
  });

  function openModal(mode: Mode): void {
    currentPassword = '';
    newPassword = '';
    confirmPassword = '';
    formError = null;
    modalMode = mode;
  }

  function closeModal(): void {
    if (busy) return;
    currentPassword = '';
    newPassword = '';
    confirmPassword = '';
    formError = null;
    modalMode = null;
  }

  async function submit(e: Event): Promise<void> {
    e.preventDefault();
    if (!modalMode || busy) return;
    formError = null;

    if (modalMode !== 'disable') {
      if (newPassword.length < MIN_CHARS) {
        formError = $tr('security.errShort', { min: MIN_CHARS });
        return;
      }
      if (newPassword !== confirmPassword) {
        formError = $tr('security.errMismatch');
        return;
      }
    }

    busy = true;
    try {
      const next = await configureAppLock(
        modalMode === 'enable' ? null : currentPassword,
        modalMode === 'disable' ? null : newPassword
      );
      enabled = next;
      modalMode = null;
      currentPassword = '';
      newPassword = '';
      confirmPassword = '';
    } catch (err) {
      formError = message(err);
    } finally {
      busy = false;
    }
  }
</script>

<Surface class="p-5">
  <h2 class="mb-3 text-sm font-semibold">{$tr('security.title')}</h2>
  <div class="flex items-center justify-between gap-4">
    <div class="min-w-0">
      <p class="text-sm">{$tr('security.appLock')}</p>
      <p class="text-xs text-muted">
        {$tr('security.appLockHint')}
        {#if enabled !== null}
          · {enabled ? $tr('security.enabled') : $tr('security.disabled')}
        {/if}
      </p>
    </div>
    <div class="flex shrink-0 items-center gap-2">
      {#if enabled}
        <button type="button" class={pill} onclick={() => openModal('change')}>
          {$tr('security.change')}
        </button>
        <button type="button" class={pill} onclick={() => openModal('disable')}>
          {$tr('security.disable')}
        </button>
      {:else}
        <button type="button" class={pill} disabled={enabled === null} onclick={() => openModal('enable')}>
          {$tr('security.enable')}
        </button>
      {/if}
    </div>
  </div>
</Surface>

{#if modalMode}
  {const title = $derived(
    modalMode === 'enable'
      ? $tr('security.enableTitle')
      : modalMode === 'change'
        ? $tr('security.changeTitle')
        : $tr('security.disableTitle')
  )}
  <Modal label={title} onClose={closeModal}>
    <div class="border-b border-line px-5 py-4">
      <h2 class="text-base font-semibold tracking-tight">{title}</h2>
    </div>
    <form class="space-y-3 px-5 py-4" onsubmit={submit}>
      {#if modalMode !== 'enable'}
        <div>
          <label class="mb-1 block text-xs text-muted" for="sec-current">
            {$tr('security.currentPassword')}
          </label>
          <input
            id="sec-current"
            type="password"
            autocomplete="current-password"
            class={field}
            disabled={busy}
            bind:value={currentPassword}
          />
        </div>
      {/if}
      {#if modalMode !== 'disable'}
        <div>
          <label class="mb-1 block text-xs text-muted" for="sec-new">
            {$tr('security.newPassword')}
          </label>
          <input
            id="sec-new"
            type="password"
            autocomplete="new-password"
            class={field}
            disabled={busy}
            bind:value={newPassword}
          />
        </div>
        <div>
          <label class="mb-1 block text-xs text-muted" for="sec-confirm">
            {$tr('security.confirmPassword')}
          </label>
          <input
            id="sec-confirm"
            type="password"
            autocomplete="new-password"
            class={field}
            disabled={busy}
            bind:value={confirmPassword}
          />
        </div>
      {/if}
      {#if formError}
        <p class="text-xs text-status-bad" role="alert">{formError}</p>
      {/if}
      <div class="flex justify-end gap-2 pt-2">
        <Button variant="ghost" disabled={busy} onclick={closeModal}>
          {$tr('security.cancel')}
        </Button>
        <Button variant="primary" type="submit" disabled={busy}>
          {$tr('security.save')}
        </Button>
      </div>
    </form>
  </Modal>
{/if}
