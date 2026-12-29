<script lang="ts">
  import { onMount } from 'svelte';
  import type { StoredKeyPayload } from '#lib/backend/contract.ts';
  import { Surface, Chip, Icon, Button } from '#lib/ui/index.ts';
  import { addVaultKey, deleteVaultKey } from '#lib/backend/gateway.ts';
  import { vaultKeys, reloadVaultKeys } from '#lib/features/vault/vaultKeys.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';
  import Modal from '#lib/ui/DialogShell.svelte';

  type ModalState = { kind: 'add' } | { kind: 'delete'; key: StoredKeyPayload };

  let query = $state('');
  let modal = $state<ModalState | null>(null);

  let name = $state('');
  let pastedKey = $state('');
  let formFault = $state<string | null>(null);
  let submitting = $state(false);

  const visible = $derived(
    $vaultKeys.filter((k) => {
      const q = query.trim().toLowerCase();
      if (!q) return true;
      return k.name.toLowerCase().includes(q) || k.keyType.toLowerCase().includes(q);
    })
  );

  const message = (e: unknown): string => (e instanceof Error ? e.message : String(e));

  onMount(async () => {
    try {
      await reloadVaultKeys();
    } catch (e) {
      faultBanner.set(message(e));
    }
  });

  function openImport(): void {
    name = '';
    pastedKey = '';
    formFault = null;
    modal = { kind: 'add' };
  }

  async function submitImport(e: Event): Promise<void> {
    e.preventDefault();
    formFault = null;
    submitting = true;
    try {
      await addVaultKey(name, pastedKey);
      await reloadVaultKeys();
      modal = null;
    } catch (err) {
      formFault = message(err);
    } finally {
      submitting = false;
    }
  }

  async function confirmRemoval(id: string): Promise<void> {
    try {
      await deleteVaultKey(id);
      await reloadVaultKeys();
    } catch (err) {
      faultBanner.set(message(err));
    }
    modal = null;
  }

  const search =
    'h-9 w-full border border-line bg-surface px-3 text-[13px] text-fg placeholder:text-faint focus-visible:border-line-strong focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-focus';
  const pillClass = 'ctl px-3';
  const field =
    'w-full rounded-sm border border-line bg-surface-inset px-3 py-2 text-sm text-fg placeholder:text-faint focus:border-accent focus:outline-none';
</script>

<section class="flex h-full flex-col px-6 pb-6 pt-3">
  <div class="mb-5 flex items-center gap-3">
    <h1 class="text-lg font-semibold tracking-tight">{$tr('keys.title')}</h1>
    <div class="ml-auto w-full max-w-xs">
      <input
        bind:value={query}
        class={search}
        placeholder={$tr('keys.filterPlaceholder')}
        aria-label={$tr('keys.filterPlaceholder')}
      />
    </div>
    <button type="button" class={pillClass} onclick={openImport}>
      <Icon name="plus" size={14} />
      {$tr('keys.add')}
    </button>
  </div>

  {#if visible.length === 0}
    <div class="flex flex-1 flex-col items-center justify-center gap-2 text-center">
      {#if $vaultKeys.length === 0}
        <p class="font-medium">{$tr('keys.emptyTitle')}</p>
        <p class="text-sm text-muted">{$tr('keys.emptyHint')}</p>
        <button type="button" class="{pillClass} mt-2" onclick={openImport}>
          <Icon name="plus" size={14} />
          {$tr('keys.add')}
        </button>
      {:else}
        <p class="font-medium">{$tr('keys.emptyFilteredTitle')}</p>
        <p class="text-sm text-muted">{$tr('keys.emptyFilteredHint')}</p>
      {/if}
    </div>
  {:else}
    <div class="space-y-2">
      {#each visible as k (k.id)}
        <Surface class="flex items-center justify-between gap-4 px-4 py-3">
          <div class="min-w-0 flex-1">
            <div class="flex flex-wrap items-center gap-2">
              <span class="truncate text-sm font-semibold text-fg">{k.name}</span>
              <Chip>{k.keyType}</Chip>
              {#if k.encrypted}
                <Chip>{$tr('keys.passphraseBadge')}</Chip>
              {/if}
            </div>
            <p class="mt-1 truncate font-mono text-xs text-faint" title={k.path}>{k.path}</p>
          </div>
          <Button
            variant="ghost"
            title={$tr('common.delete')}
            onclick={() => (modal = { kind: 'delete', key: k })}
          >
            {$tr('common.delete')}
          </Button>
        </Surface>
      {/each}
    </div>
  {/if}
</section>

{#if modal?.kind === 'add'}
  <Modal label={$tr('keys.addTitle')} onClose={() => (modal = null)}>
    <div class="px-5 py-4">
      <h2 class="mb-4 text-sm font-semibold text-fg">{$tr('keys.addTitle')}</h2>
      <form class="space-y-4" onsubmit={submitImport}>
        <label class="flex flex-col gap-1 text-xs font-medium text-muted">
          <span>{$tr('keys.nameLabel')}</span>
          <input bind:value={name} class={field} placeholder={$tr('keys.namePlaceholder')} required />
        </label>

        <label class="flex flex-col gap-1 text-xs font-medium text-muted">
          <span>{$tr('keys.privateKeyLabel')}</span>
          <textarea
            bind:value={pastedKey}
            rows="8"
            class="{field} resize-y font-mono text-xs"
            placeholder={'-----BEGIN ' +
              'OPENSSH PRIVATE KEY-----\n...\n-----END ' +
              'OPENSSH PRIVATE KEY-----'}
            spellcheck="false"
            required></textarea>
        </label>

        {#if formFault}
          <p class="rounded-sm border border-danger/40 bg-danger/10 px-3 py-2 text-xs text-danger">
            {formFault}
          </p>
        {/if}

        <div class="flex justify-end gap-2 pt-1">
          <Button variant="ghost" type="button" onclick={() => (modal = null)}>{$tr('common.cancel')}</Button>
          <Button variant="primary" type="submit" disabled={submitting}>
            {submitting ? $tr('common.saving') : $tr('keys.saveKey')}
          </Button>
        </div>
      </form>
    </div>
  </Modal>
{:else if modal?.kind === 'delete'}
  {const target = $derived(modal.key)}
  <Modal label={$tr('keys.deleteTitle')} onClose={() => (modal = null)}>
    <div class="space-y-3 px-5 py-4">
      <h2 class="text-sm font-semibold">{$tr('keys.deleteTitle')}</h2>
      <p class="text-sm text-muted">
        {$tr('keys.deleteConfirm', { name: target.name })}
      </p>
      <div class="flex justify-end gap-2 pt-1">
        <Button variant="ghost" onclick={() => (modal = null)}>{$tr('common.cancel')}</Button>
        <Button variant="primary" onclick={() => confirmRemoval(target.id)}>{$tr('common.delete')}</Button>
      </div>
    </div>
  </Modal>
{/if}
