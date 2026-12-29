<script lang="ts">
  // Confirmation requested ahead of a key setup ( note, 2026-10-09): it modifies this
  // computer and, when sudo is used, the server's login for all users. `rerun` is the
  // second attempt from the "Password on" badge, which reuses the key Vortyx SSH
  // created earlier.
  import { onMount } from 'svelte';
  import type { HostPayload } from '#lib/backend/contract.ts';
  import Modal from '#lib/ui/DialogShell.svelte';
  import { Button } from '#lib/ui/index.ts';
  import { privateKeyPath } from '#lib/features/provision/keyInstall.ts';
  import { privacyMode, shownHost } from '#lib/shared/privacy.ts';
  import { onWindows } from '#lib/shared/runtimeOs.ts';

  let {
    host,
    rerun,
    onConfirm,
    onCancel
  }: { host: HostPayload; rerun: boolean; onConfirm: () => void; onCancel: () => void } = $props();

  const keyPath = $derived(privateKeyPath(host.name, onWindows));

  // `actions` lists Cancel first. Focus is set manually: Modal gives no initial focus,
  // and `autofocus` is ignored as long as the opening button keeps focus.
  let actions = $state<HTMLElement>();
  onMount(() => actions?.querySelector('button')?.focus());
</script>

<Modal label={rerun ? 'Turn off password login' : 'Set up key login'} onClose={onCancel}>
  <div class="space-y-3 px-5 py-4">
    <h2 class="text-sm font-semibold">
      {rerun ? `Turn off password login on ${host.name}?` : `Set up key login for ${host.name}?`}
    </h2>
    <ul class="list-disc space-y-1.5 pl-5 text-sm text-muted">
      {#if rerun}
        <li>
          Reuse the login key Vortyx SSH made before, or create it again if it is gone:
          <span class="break-all font-mono text-xs">{keyPath}</span>
        </li>
      {:else}
        <li>
          Create a login key on this computer:
          <span class="break-all font-mono text-xs">{keyPath}</span> (no passphrase)
        </li>
      {/if}
      <li>
        Add it to
        <span class="break-all font-mono text-xs">{host.user}@{shownHost(host.hostname, $privacyMode)}</span>,
        so this computer logs in without a password
      </li>
      <li>
        Turn off password login on the server for every account and device, if your account can use sudo
        without a password. A backup of the server's SSH settings is kept.
      </li>
    </ul>
    <p class="text-xs text-faint">
      Password login is turned off only after the new key is tested. Keep the key file: if you lose it, you'll
      need your hosting provider's console to get back in.
    </p>
    <div class="flex justify-end gap-2 pt-1" bind:this={actions}>
      <Button variant="ghost" onclick={onCancel}>Cancel</Button>
      <Button variant="primary" onclick={onConfirm}>
        {rerun ? 'Turn off password login' : 'Set up key login'}
      </Button>
    </div>
  </div>
</Modal>
