<script lang="ts" module>
  import type { GlyphName } from '#lib/ui/index.ts';

  /** One entry of the menu a right-click opens on a row. */
  export type PaneMenuItem = {
    label: string;
    icon: GlyphName;
    /** Destructive actions are tinted like the rest of the app does. */
    danger?: boolean;
    run: () => void;
  };
</script>

<script lang="ts">
  // A single side of the dual-pane SFTP browser: a header with the current path
  // and a toolbar supplied by the parent, followed by the entry list. A single click only
  // highlights a row; double-clicking (or pressing Enter on it) opens a directory (or the `..`
  // row) or previews a file; the leading checkbox selects it for a batch transfer/delete. Pressing a row can begin a drag (the parent owns the drag
  // and flags the pane `dropActive` while it is the target); the parent locates the pane and the
  // folder beneath the pointer through `data-pane` and `data-dir-path`.
  // A right-click (or the Menu key / Shift+F10) on a row opens a menu built by the parent
  // through `menuActions`, so the pane never decides what an action means.
  // While a listing is incoming, the current one is dimmed: a remote one may wait behind a transfer.
  // Only semantic tokens — no colour literals.
  import type { Snippet } from 'svelte';
  import { Icon } from '#lib/ui/index.ts';
  import type { DirItemPayload } from '#lib/backend/contract.ts';
  import { humanSize, humanDate, type PaneState, type PaneId } from '#lib/features/files/filesStore.ts';
  import { disguiseText } from '#lib/shared/privacy.ts';
  import { tick } from 'svelte';
  import { pick, focusFirstItem, stepMenu, showMenuAt } from '#lib/ui/menuNav.ts';

  let {
    title,
    side,
    pane,
    dropActive = false,
    dropDir,
    onNavigate,
    onToggleMark,
    onPreview,
    onDragStart,
    menuActions,
    canBack = false,
    canForward = false,
    onBack,
    onForward,
    toolbar
  }: {
    title: string;
    side: PaneId;
    pane: PaneState;
    /** A drag that is underway has the pane as its target. */
    dropActive?: boolean;
    /** Row of the folder beneath the pointer whenever this pane is the drop target. */
    dropDir?: string;
    onNavigate: (entry: DirItemPayload) => void;
    onToggleMark: (path: string) => void;
    onPreview: (entry: DirItemPayload) => void;
    onDragStart?: (entry: DirItemPayload, event: PointerEvent) => void;
    /** The actions offered for a row; an empty list shows no menu. */
    menuActions?: (entry: DirItemPayload) => PaneMenuItem[];
    /** History of the pane, kept by the parent: whether each direction has somewhere to go. */
    canBack?: boolean;
    canForward?: boolean;
    onBack?: () => void;
    onForward?: () => void;
    toolbar?: Snippet;
  } = $props();

  // The row the user last clicked, kept so it stays highlighted until it is opened.
  let highlighted = $state<string | null>(null);

  function open(entry: DirItemPayload): void {
    highlighted = null;
    if (entry.isDir) onNavigate(entry);
    else onPreview(entry);
  }

  // Up is the `..` row the listing already carries: nothing is parsed out of the path, so it
  // is right for POSIX and Windows paths alike, and is absent exactly at a root.
  const parent = $derived(pane.entries.find((entry) => entry.name === '..'));

  const navClass =
    'inline-grid size-6 shrink-0 place-items-center rounded-sm border border-line text-muted transition ' +
    'hover:border-line-strong hover:bg-accent hover:text-accent-fg ' +
    'focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus ' +
    'disabled:cursor-not-allowed disabled:opacity-40 disabled:hover:border-line disabled:hover:bg-transparent ' +
    'disabled:hover:text-muted';

  let menuEl = $state<HTMLElement>();
  let menu = $state<{ label: string; items: PaneMenuItem[] }>({ label: '', items: [] });

  // The menu is positioned by hand: it appears at the pointer, then is nudged back inside
  // the window so its edges are never clipped.
  async function openMenu(e: MouseEvent, entry: DirItemPayload): Promise<void> {
    if (!menuActions) return;
    e.preventDefault();
    const items = entry.name === '..' ? [] : menuActions(entry);
    if (items.length === 0) return;
    // A keyboard-triggered event may carry no pointer position: fall back to the row itself.
    const from =
      e.clientX === 0 && e.clientY === 0 ? (e.currentTarget as HTMLElement).getBoundingClientRect() : null;
    const x = from ? from.left + 24 : e.clientX;
    const y = from ? from.bottom : e.clientY;
    highlighted = entry.path;
    menu = { label: entry.name, items };
    await tick();
    if (!menuEl) return;
    showMenuAt(menuEl, x, y);
  }

  const rowClass =
    'flex w-full min-w-0 items-center gap-2 rounded-sm px-2 py-1.5 text-left text-sm transition ' +
    'focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus';
  // The date column shows up when the pane is wide enough to leave names readable. It
  // never wraps: with GDK_DPI_SCALE, the rem it is sized in may shrink under its text.
  const modifiedColumn = 'hidden min-w-36 shrink-0 whitespace-nowrap text-right lg:inline';
</script>

<section
  aria-label={title}
  aria-busy={pane.loading}
  data-pane={side}
  class="flex min-h-0 min-w-0 flex-1 flex-col transition
    {dropActive ? 'bg-surface-inset ring-2 ring-inset ring-accent' : ''}"
>
  <header class="shrink-0 border-b border-line px-3 py-2.5">
    <div class="flex items-center justify-between gap-2">
      <h2 {title} class="truncate text-xs font-semibold uppercase tracking-[0.14em] text-muted">
        {title}
      </h2>
      <div class="flex shrink-0 items-center gap-1">
        {@render toolbar?.()}
      </div>
    </div>
    <div class="mt-1 flex items-center gap-2 text-xs text-faint">
      <div class="flex shrink-0 items-center gap-1" role="group" aria-label="{title} navigation">
        <button
          type="button"
          class={navClass}
          title="Back"
          aria-label="Back in {title}"
          disabled={!canBack}
          onclick={() => onBack?.()}
        >
          <Icon name="arrow-left" size={13} />
        </button>
        <button
          type="button"
          class={navClass}
          title="Forward"
          aria-label="Forward in {title}"
          disabled={!canForward}
          onclick={() => onForward?.()}
        >
          <Icon name="arrow-right" size={13} />
        </button>
        <button
          type="button"
          class={navClass}
          title="Up one level"
          aria-label="Up one level in {title}"
          disabled={!parent}
          onclick={() => parent && onNavigate(parent)}
        >
          <Icon name="arrow-up" size={13} />
        </button>
      </div>
      <span class="min-w-0 truncate font-mono" title={pane.path}>{pane.path || '—'}</span>
      {#if pane.loading && pane.entries.length > 0}
        <span class="shrink-0">Loading…</span>
      {/if}
    </div>
  </header>

  <div class="min-h-0 flex-1 overflow-y-auto px-1.5 py-1.5">
    {#if pane.error}
      <p class="px-2 py-6 text-center text-sm text-status-crit">{$disguiseText(pane.error)}</p>
    {:else if pane.loading && pane.entries.length === 0}
      <p class="px-2 py-6 text-center text-sm text-faint">Loading…</p>
    {:else if pane.entries.length === 0}
      <p class="px-2 py-6 text-center text-sm text-faint">Empty directory</p>
    {:else}
      <div
        class="flex items-center gap-2 px-2 pb-1 pl-[2.125rem] text-[0.65rem] font-semibold uppercase
          tracking-[0.12em] text-faint"
        aria-hidden="true"
      >
        <span class="min-w-0 flex-1 pl-[1.4rem]">Name</span>
        <span class="shrink-0">Size</span>
        <span class={modifiedColumn}>Modified</span>
      </div>
      <ul class="space-y-0.5 transition-opacity {pane.loading ? 'opacity-50' : ''}">
        {#each pane.entries as entry, i (i)}
          {const isUpEntry = $derived(entry.name === '..')}
          {const marked = $derived(pane.marked.has(entry.path))}
          {const dropHint = $derived(dropActive && entry.isDir && dropDir === entry.path)}
          <li
            class="flex items-center gap-1.5 rounded-sm {dropHint ? 'ring-2 ring-accent' : ''}"
            data-dir-path={entry.isDir ? entry.path : undefined}
            oncontextmenu={(e) => openMenu(e, entry)}
          >
            {#if isUpEntry}
              <span class="h-4 w-4 shrink-0"></span>
            {:else}
              <button
                type="button"
                role="checkbox"
                aria-checked={marked}
                aria-label="Mark {entry.name}"
                class="grid h-4 w-4 shrink-0 place-items-center rounded-sm border transition
                  focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus
                  {marked ? 'border-accent bg-accent text-accent-fg' : 'border-line-strong text-transparent'}"
                onclick={() => onToggleMark(entry.path)}
              >
                {#if marked}<Icon name="check" size={11} />{/if}
              </button>
            {/if}
            <button
              type="button"
              class="{rowClass} hover:bg-surface-inset hover:text-fg
                {highlighted === entry.path ? 'bg-surface-inset text-fg' : 'text-muted'}"
              title={entry.name}
              onclick={() => (highlighted = entry.path)}
              ondblclick={() => open(entry)}
              onkeydown={(e) => {
                if (e.key !== 'Enter') return;
                e.preventDefault();
                open(entry);
              }}
              onpointerdown={(e) => onDragStart?.(entry, e)}
            >
              <Icon name={entry.isDir ? 'folder' : 'file'} size={15} />
              <span class="min-w-0 flex-1 truncate {entry.isDir ? 'font-medium text-fg' : ''}">
                {entry.name}
              </span>
              {#if !entry.isDir}
                <span class="shrink-0 tabular-nums text-xs text-faint">{humanSize(entry.size)}</span>
              {/if}
              {#if !isUpEntry}
                <span
                  class="{modifiedColumn} tabular-nums text-xs text-faint"
                  title={entry.modified != null ? `Modified ${humanDate(entry.modified, true)}` : undefined}
                >
                  {humanDate(entry.modified)}
                </span>
              {/if}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </div>

  <div
    bind:this={menuEl}
    popover="auto"
    role="menu"
    aria-label="Actions for {menu.label}"
    class="menu"
    tabindex="-1"
    ontoggle={focusFirstItem}
    onkeydown={stepMenu}
  >
    {#each menu.items as item (item.label)}
      <button
        type="button"
        role="menuitem"
        class="menu-item {item.danger ? 'text-status-crit' : ''}"
        onclick={(e) => pick(e, item.run)}
      >
        <Icon name={item.icon} size={14} />
        {item.label}
      </button>
    {/each}
  </div>
</section>
