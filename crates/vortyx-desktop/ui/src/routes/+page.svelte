<!-- The content tracks the active entity: exactly one of Dashboard,
     Snippets, or a single session. Terminal and SFTP tabs sit in a persistent layer so
     that their scrollback / byte stream (terminal) and pane state (SFTP) survive switching
     away — only visibility is toggled. The fetch_inventory call supplies the status-bar count. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { getInventory } from '#lib/backend/gateway.ts';
  import { inventory } from '#lib/features/fleet/inventory.ts';
  import { reloadVaultKeys } from '#lib/features/vault/vaultKeys.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { activeTarget } from '#lib/app/activeTarget.ts';
  import { tabs } from '#lib/app/tabs.ts';
  import AppShell from '#lib/app/Workspace.svelte';
  import Dashboard from '#lib/features/fleet/FleetView.svelte';
  import Keys from '#lib/features/vault/KeyVault.svelte';
  import Snippets from '#lib/features/recipes/RecipeLibrary.svelte';
  import Settings from '#lib/features/preferences/Preferences.svelte';
  import TerminalView from '#lib/features/console/ConsoleView.svelte';
  import SftpView from '#lib/features/files/FileBrowser.svelte';

  onMount(async () => {
    try {
      inventory.set(await getInventory());
      await reloadVaultKeys();
    } catch (err) {
      faultBanner.set(err instanceof Error ? err.message : String(err));
    }
  });

  const activeTabId = $derived($activeTarget.kind === 'session' ? $activeTarget.id : null);
  // The overlay belongs to a selector (Dashboard/Snippets); the persistent
  // layer belongs to a session. The two are mutually exclusive — the exactly-one-active invariant.
  const navItemActive = $derived(
    $activeTarget.kind === 'dashboard' ||
      $activeTarget.kind === 'keys' ||
      $activeTarget.kind === 'snippets' ||
      $activeTarget.kind === 'settings'
  );
</script>

<AppShell>
  <div class="relative h-full">
    {#each $tabs as s (s.id)}
      {#if s.kind === 'terminal'}
        <TerminalView session={s} active={activeTabId === s.id} />
      {:else}
        <SftpView session={s} active={activeTabId === s.id} />
      {/if}
    {/each}

    {#if navItemActive}
      <div class="absolute inset-0">
        <div class="h-full overflow-auto overscroll-contain">
          {#if $activeTarget.kind === 'dashboard'}
            <Dashboard />
          {:else if $activeTarget.kind === 'keys'}
            <Keys />
          {:else if $activeTarget.kind === 'snippets'}
            <Snippets />
          {:else if $activeTarget.kind === 'settings'}
            <Settings />
          {/if}
        </div>
      </div>
    {/if}
  </div>
</AppShell>
