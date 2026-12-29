<script lang="ts">
  // Fixed chrome that wraps a single piece of content: the top bar (pages, search,
  // window controls), the session tab row, the content itself, and the status strip.
  // The content is handed in, while the chrome stays the same across navigation.
  import type { Snippet } from 'svelte';
  import TopBar from '#lib/app/TopBar.svelte';
  import SessionTabs from '#lib/app/SessionTabs.svelte';
  import StatusBar from '#lib/app/StatusFooter.svelte';
  import CommandPalette from '#lib/app/CommandSearch.svelte';
  import SupportModal from '#lib/app/SponsorDialog.svelte';
  import KeySetupProgress from '#lib/features/provision/KeyInstallProgress.svelte';
  import PassphrasePrompt from '#lib/features/auth/UnlockPrompt.svelte';
  import PasswordPrompt from '#lib/features/auth/LoginPrompt.svelte';
  import UpdateBanner from '#lib/app/ReleaseBanner.svelte';
  import { sponsorDialog } from '#lib/app/sponsor.ts';
  import { get } from 'svelte/store';
  import { isTabCloseChord, isPrivacyChord } from '#lib/app/chords.ts';
  import { activeTarget } from '#lib/app/activeTarget.ts';
  import { commandSearch } from '#lib/app/commandSearch.ts';
  import { modalFlags } from '#lib/app/modalFlags.ts';
  import { closeSessionTab } from '#lib/app/tabNav.ts';
  import { onMacOS } from '#lib/shared/runtimeOs.ts';
  import { privacyMode } from '#lib/shared/privacy.ts';

  let { children }: { children: Snippet } = $props();

  function handleGlobalKey(e: KeyboardEvent): void {
    if (onMacOS && isTabCloseChord(e)) {
      // Behaves like the tab's own close button, never closing the window, which uses ⌘⇧W.
      e.preventDefault();
      // Although the palette is not a dialog, it still covers the session.
      if (get(commandSearch).open) return;
      const active = get(activeTarget);
      if (get(modalFlags).length === 0 && active.kind === 'session') closeSessionTab(active.id);
    } else if (isPrivacyChord(e)) {
      e.preventDefault();
      privacyMode.toggle();
    }
  }
</script>

<svelte:window onkeydown={handleGlobalKey} />

<div class="relative flex h-screen flex-col overflow-hidden bg-bg text-fg">
  <TopBar />
  <SessionTabs />
  <main class="min-h-0 flex-1 overflow-hidden">
    {@render children()}
  </main>
  <StatusBar />
  <CommandPalette />
  {#if $sponsorDialog}
    <SupportModal />
  {/if}
  <KeySetupProgress />
  <PassphrasePrompt />
  <PasswordPrompt />
  <UpdateBanner />
</div>
