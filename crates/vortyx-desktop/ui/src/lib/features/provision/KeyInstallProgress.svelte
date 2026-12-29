<script lang="ts">
  // Progress panel for the automatic SSH-key setup. It shows the active run taken from
  // the keySetup store: a progress bar split in steps while running, followed by the final
  // outcome (full or partial success / failure / rollback), each one stating what happened
  // to the server's password login. On the first 'complete', or on a failure that might
  // have left password login off, the host list is reloaded a single time — the backend had
  // already written hosts.toml, so the card has to refresh to reflect the new hasKey /
  // passwordAuthDisabled, and "Open terminal" has to use the saved key. It is mounted
  // globally (AppShell) so that it survives leaving the Dashboard in the middle of a run.
  import Modal from '#lib/ui/DialogShell.svelte';
  import { Button, Icon, StatusDot } from '#lib/ui/index.ts';
  import { keyInstall, clearInstall } from '#lib/features/provision/keyInstall.ts';
  import { reloadInventory } from '#lib/backend/gateway.ts';
  import { openSessionTab } from '#lib/app/tabNav.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { disguiseText } from '#lib/shared/privacy.ts';

  const message = (e: unknown): string => (e instanceof Error ? e.message : String(e));

  // Hosts are reloaded one time for each run that may have saved a key. It is cleared while a
  // run has not, so running setup again on the same host triggers another reload.
  let reloadedHost = $state<string | null>(null);
  // The terminal waits on it, so that it connects using the key the backend has just saved.
  let inventoryReloaded: Promise<unknown> = Promise.resolve();
  const SSHD_BACKUP_GLOB = '/etc/ssh/sshd_config.vtx_backup.*';

  async function openShellTab(hostName: string): Promise<void> {
    await inventoryReloaded;
    openSessionTab('terminal', hostName);
    clearInstall();
  }

  $effect(() => {
    const run = $keyInstall;
    if (!run) return;
    const phase = run.phase;
    if (phase.kind === 'complete' || (phase.kind === 'failed' && phase.passwordMayBeOff)) {
      if (reloadedHost !== run.hostName) {
        reloadedHost = run.hostName;
        inventoryReloaded = reloadInventory().catch((e) => faultBanner.set(message(e)));
      }
    } else if (reloadedHost === run.hostName) {
      reloadedHost = null;
    }
  });
</script>

{#if $keyInstall}
  {const run = $derived($keyInstall)}
  {const phase = $derived(run.phase)}
  <Modal label="Key setup" onClose={clearInstall}>
    <div class="space-y-4 px-5 py-4">
      <div class="flex items-center gap-2.5">
        <Icon name="key" size={16} />
        <h2 class="min-w-0 truncate text-sm font-semibold">SSH key setup — {run.hostName}</h2>
      </div>

      {#if phase.kind === 'running'}
        {const index = $derived(phase.step?.index ?? 0)}
        {const total = $derived(phase.step?.total ?? 6)}
        <div class="space-y-2">
          <div class="flex items-center justify-between gap-3 text-xs">
            <span class="min-w-0 truncate text-muted">{phase.step?.description ?? 'Connecting…'}</span>
            <span class="shrink-0 tabular-nums text-faint">{index}/{total}</span>
          </div>
          <div class="h-1.5 overflow-hidden rounded-sm bg-surface-inset">
            <div
              class="h-full rounded-sm bg-accent transition-[width] duration-300"
              style="width: {total ? Math.round((index / total) * 100) : 0}%"
            ></div>
          </div>
        </div>
        <p class="text-xs text-faint">
          Generating a key, authorising it on the server, and — with sudo — disabling password auth. Password
          auth is never disabled before key auth is verified.
        </p>
      {:else if phase.kind === 'complete'}
        <div class="flex items-start gap-2.5">
          <span class="mt-0.5 shrink-0">
            <StatusDot status={phase.passwordOff ? 'ok' : 'warn'} size={9} />
          </span>
          <div class="min-w-0 space-y-1">
            {#if phase.passwordOff}
              <p class="text-sm font-medium">Key login is set up and password login is off</p>
              <p class="break-all font-mono text-xs text-muted">{phase.keyPath}</p>
              <p class="text-xs text-faint">
                The server's SSH settings were changed; a backup is kept at
                <span class="break-all font-mono">{SSHD_BACKUP_GLOB}</span>.
              </p>
              <p class="text-xs text-faint">The password saved in Vortyx SSH was removed.</p>
            {:else}
              <p class="text-sm font-medium">
                Key login works. Password login is still on — Vortyx SSH needs sudo without a password prompt
                to change server settings.
              </p>
              <p class="break-all font-mono text-xs text-muted">{phase.keyPath}</p>
              <p class="text-xs text-faint">Your saved password was kept.</p>
            {/if}
          </div>
        </div>
        <div class="flex justify-end">
          <Button variant="primary" onclick={clearInstall}>Done</Button>
        </div>
      {:else if phase.kind === 'failed'}
        <div class="flex items-start gap-2.5">
          <span class="mt-0.5 shrink-0"><StatusDot status="crit" size={9} /></span>
          <div class="min-w-0 space-y-1">
            {#if phase.passwordMayBeOff}
              <p class="text-sm font-medium">Key setup failed — password login may be off</p>
              <p class="text-xs text-muted">
                The server's SSH settings may have been changed. Password login may be off now, or after the
                SSH service next restarts. The new key was saved for this host.
              </p>
              <p class="text-xs text-muted">
                To see, open a terminal and run
                <span class="break-all font-mono">sudo sshd -T | grep -i passwordauthentication</span>.
              </p>
              <p class="text-xs text-muted">
                To turn passwords back on, restore
                <span class="font-mono">/etc/ssh/sshd_config</span> from the newest
                <span class="break-all font-mono">{SSHD_BACKUP_GLOB}</span> and reload sshd. If you can't log in,
                use your hosting provider's console.
              </p>
            {:else}
              <p class="text-sm font-medium">Key setup failed</p>
            {/if}
            <p class="break-words text-xs text-muted">{$disguiseText(phase.error)}</p>
            {#if !phase.passwordMayBeOff}
              <p class="text-xs text-faint">Password login was not changed.</p>
            {/if}
          </div>
        </div>
        <div class="flex justify-end gap-2">
          {#if phase.passwordMayBeOff}
            <Button variant="secondary" onclick={() => openShellTab(run.hostName)}>Open terminal</Button>
          {/if}
          <Button variant="ghost" onclick={clearInstall}>Close</Button>
        </div>
      {:else}
        <div class="flex items-start gap-2.5">
          <span class="mt-0.5 shrink-0"><StatusDot status="warn" size={9} /></span>
          <div class="min-w-0 space-y-1">
            <p class="text-sm font-medium">Password login was turned back on</p>
            <p class="text-xs text-muted">
              A step after password login was turned off failed, so Vortyx SSH restored the server's SSH
              settings from its backup. Password login works as before.
            </p>
            <p class="break-words text-xs text-faint">Cause: {$disguiseText(phase.result)}</p>
          </div>
        </div>
        <div class="flex justify-end">
          <Button variant="ghost" onclick={clearInstall}>Close</Button>
        </div>
      {/if}
    </div>
  </Modal>
{/if}
