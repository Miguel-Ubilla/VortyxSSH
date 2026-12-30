<script lang="ts">
  // Top bar of the window, which also serves as its title bar on Windows/Linux: brand,
  // the (segmented) page switch, the ⌘K search field, and the quick actions. Dragging
  // anywhere on the strip moves the window; each control inside opts out. Pages carry
  // `aria-current` instead of being tabs — they are navigation, so using the tab
  // pattern for them would be incorrect.
  import BrandMark from '#lib/ui/BrandMark.svelte';
  import ThemeToggle from '#lib/ui/SchemeSwitch.svelte';
  import WindowControls from '#lib/app/WindowControls.svelte';
  import { Icon } from '#lib/ui/index.ts';
  import { activeTarget } from '#lib/app/activeTarget.ts';
  import { commandSearch } from '#lib/app/commandSearch.ts';
  import { sponsorDialog } from '#lib/app/sponsor.ts';
  import { searchChordLabel } from '#lib/app/chords.ts';
  import { openSessionTab } from '#lib/app/tabNav.ts';
  import type { TabKind } from '#lib/app/tabs.ts';
  import { tr, type MessageKey } from '#lib/shared/lang/catalog.ts';

  type Page = { kind: 'dashboard' | 'keys' | 'snippets'; label: MessageKey; open: () => void };

  // Action-first spawn: the host is requested first, then a session of that kind is
  // opened. If the picker is dismissed, nothing gets opened.
  async function spawnOn(kind: TabKind): Promise<void> {
    const host = await commandSearch.pickHost();
    if (host) openSessionTab(kind, host.name);
  }

  const spawners: { kind: TabKind; label: MessageKey }[] = [
    { kind: 'terminal', label: 'nav.terminal' },
    { kind: 'sftp', label: 'nav.sftp' }
  ];

  const pages: Page[] = [
    { kind: 'dashboard', label: 'nav.dashboard', open: activeTarget.selectDashboard },
    { kind: 'keys', label: 'nav.keys', open: activeTarget.selectKeys },
    { kind: 'snippets', label: 'nav.snippets', open: activeTarget.selectSnippets }
  ];
</script>

<header
  data-tauri-drag-region
  class="flex h-(--topbar-h) shrink-0 items-center gap-3 border-b border-line bg-surface ps-[calc(var(--lights-w)+1rem)]"
>
  <div class="pointer-events-none flex items-center gap-2.5">
    <BrandMark size={20} />
    <span class="text-[15px] font-extrabold tracking-[0.14em] uppercase">
      Vortyx<span class="text-muted font-semibold">&nbsp;SSH</span>
    </span>
  </div>

  <nav class="seg-group ms-3" aria-label={$tr('nav.pages')}>
    {#each pages as page (page.kind)}
      <button
        type="button"
        class="seg"
        aria-current={$activeTarget.kind === page.kind ? 'page' : undefined}
        onclick={page.open}
      >
        {$tr(page.label)}
      </button>
    {/each}
  </nav>

  <button
    type="button"
    class="ctl ms-1 h-9 min-w-0 max-w-md flex-1 justify-between px-3 font-normal text-faint"
    title={$tr('nav.commandPalette')}
    aria-label={$tr('nav.search')}
    aria-keyshortcuts="Control+K Meta+K"
    onclick={() => commandSearch.open()}
  >
    <span class="flex min-w-0 items-center gap-2.5">
      <Icon name="search" size={15} />
      <span class="truncate">{$tr('nav.searchPlaceholder')}</span>
    </span>
    <kbd class="kbd">{searchChordLabel}</kbd>
  </button>

  <div class="ms-auto flex items-center gap-1.5 pe-3">
    {#each spawners as sp (sp.kind)}
      <button type="button" class="ctl gap-1.5 px-3" onclick={() => spawnOn(sp.kind)}>
        <Icon name={sp.kind} size={14} />
        {$tr(sp.label)}
      </button>
    {/each}
    <ThemeToggle />
    <button
      type="button"
      class="ctl"
      title={$tr('nav.support')}
      aria-label={$tr('nav.support')}
      onclick={() => sponsorDialog.open()}
    >
      <Icon name="github" size={16} />
    </button>
    <button
      type="button"
      class="ctl"
      aria-current={$activeTarget.kind === 'settings' ? 'page' : undefined}
      title={$tr('nav.settings')}
      aria-label={$tr('nav.settings')}
      onclick={() => activeTarget.selectSettings()}
    >
      <Icon name="settings" size={16} />
    </button>
  </div>

  <WindowControls />
</header>
