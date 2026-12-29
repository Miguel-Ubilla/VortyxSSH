<script lang="ts">
  // Grid of server cards: a card for each host, showing live health and
  // detected services. Colour is kept for semantic state — the header dot and
  // the metric fills take theirs from `healthToken`; all the rest is ink-on-paper. The
  // `sh`/`files` buttons on each card are the host-first spawn path. Managing hosts
  // (add/edit/delete,) happens here — no separate Hosts screen exists.
  // Editing an SSH-config host adopts it into hosts.toml; that file itself is never
  // written, so Delete is the only action left as manual-only.
  import { onDestroy, tick } from 'svelte';
  import { get } from 'svelte/store';
  import type { HostPayload, HostDraftPayload } from '#lib/backend/contract.ts';
  import { Chip, StatusDot, Icon, Button, healthToken } from '#lib/ui/index.ts';
  import { pick, focusFirstItem, stepMenu, placeUnderTrigger } from '#lib/ui/menuNav.ts';
  import {
    hostTiles,
    matchHosts,
    matchStatus,
    tileHue,
    tileInitials,
    type StatusFilter,
    bucketByTag,
    sortTiles,
    moveTile,
    orderTileKeys,
    tunnelListenLabel,
    tunnelTargetLabel,
    TILE_ACTIONS,
    type HostTile
  } from '#lib/features/fleet/hostTile.ts';
  import { fleetView, type TileSort } from '#lib/features/fleet/fleetView.ts';
  import { openSessionTab } from '#lib/app/tabNav.ts';
  import { privacyMode, shownHost } from '#lib/shared/privacy.ts';
  import { inventory } from '#lib/features/fleet/inventory.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';
  import {
    storeHost,
    removeHost,
    reloadInventory,
    startKeyInstall,
    pollNow,
    startTunnel,
    stopTunnel
  } from '#lib/backend/gateway.ts';
  import { isGroupKey, isReloadKey } from '#lib/app/chords.ts';
  import { startInstall, clearInstall } from '#lib/features/provision/keyInstall.ts';
  import { blankHostForm, hostToForm } from '#lib/features/fleet/draftForm.ts';
  import {
    keepInsideScroller,
    resolveDropSlot,
    nearestScroller,
    autoScrollDelta,
    suppressNextClick
  } from '#lib/features/fleet/tileDrag.ts';
  import HostEditor from '#lib/features/fleet/HostDialog.svelte';
  import KeySetupConfirm from '#lib/features/provision/KeyInstallConfirm.svelte';
  import Modal from '#lib/ui/DialogShell.svelte';

  type ModalState =
    | { kind: 'add' }
    | { kind: 'edit'; host: HostPayload }
    | { kind: 'delete'; host: HostPayload }
    | { kind: 'keySetup'; host: HostPayload; rerun: boolean };

  let modal = $state<ModalState | null>(null);

  // Host filter: a toolbar field, beside the status segments, narrows the grid
  // as you type. Frontend-only, as with the snippet search — the core is left untouched.
  let query = $state('');
  let searchField = $state<HTMLInputElement>();
  let statusFilter = $state<StatusFilter>('all');
  // While a search is active every section stays unfolded, so no match is hidden by a fold.
  const filtering = $derived(query.trim() !== '');

  // The sort, group-by-tag (`g`) and folded sections are persisted in
  // `dashboardView`, so they outlast leaving the dashboard and restarts. Grouping preserves
  // the sort within each section. During a drag, the grid keeps the order it began
  // with (`frozen`), so a live status sort can't reshuffle cards beneath the pointer and a
  // cancelled drag saves nothing. It stores hosts rather than names, which can repeat; raw,
  // because a deep proxy would break the identity match.
  let frozen = $state.raw<HostPayload[] | null>(null);
  const tileKey = $derived(orderTileKeys($inventory));
  const visibleTiles = $derived(visibleNow(matchStatus(matchHosts($hostTiles, query), statusFilter)));
  const groups = $derived($fleetView.groupByTag ? bucketByTag(visibleTiles) : []);

  function visibleNow(cards: HostTile[]): HostTile[] {
    if (!frozen) return sortTiles(cards, $fleetView.sort, $fleetView.order, tileKey);
    const rank = new Map(frozen.map((host, i) => [host, i]));
    const at = (c: HostTile): number => rank.get(c.host) ?? rank.size;
    return [...cards].sort((a, b) => at(a) - at(b));
  }

  // View options: a native popover (it brings light dismiss, Esc and focus return).
  // The dot ensures a modified view doesn't go unnoticed.
  let viewPopup = $state<HTMLElement>();
  const viewDirty = $derived($fleetView.groupByTag || $fleetView.sort !== 'custom');

  const SORT_CHOICES: { id: TileSort; label: string }[] = [
    { id: 'custom', label: 'Custom' },
    { id: 'name', label: 'Name' },
    { id: 'status', label: 'Status' }
  ];

  // Radio group keys: the arrows select the previous/next option, and focus moves along.
  async function handleSortKey(e: KeyboardEvent): Promise<void> {
    const step = ({ ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 } as Record<string, number>)[
      e.key
    ];
    if (!step) return;
    e.preventDefault();
    const group = e.currentTarget as HTMLElement;
    const at = SORT_CHOICES.findIndex((o) => o.id === $fleetView.sort);
    fleetView.setSort(SORT_CHOICES[(at + step + SORT_CHOICES.length) % SORT_CHOICES.length].id);
    await tick();
    group.querySelector<HTMLElement>('[aria-checked="true"]')?.focus();
  }

  // Focus goes to the first control as the panel opens (the native popover restores
  // it only on close).
  function focusFirst(e: Event): void {
    if ((e as ToggleEvent).newState === 'open') viewPopup?.querySelector<HTMLElement>('button')?.focus();
  }

  // DragState to reorder, using a card's grip. Pointer events with capture, rather than HTML5
  // drag and drop, which Tauri's native file-drop handler swallows on Windows. A card can
  // move only inside its run (its section, or the whole grid). Moving under a name or status
  // sort converts it into the custom order, seeded from what is on screen, so the move is
  // relative to what the user sees.
  type DragState = {
    run: HostTile[];
    grid: string | null;
    from: number;
    pointerId: number;
    handle: HTMLElement;
    cards: HTMLElement;
    scrollHost: HTMLElement;
    x0: number;
    y0: number;
    scroll0: number;
    x: number;
    y: number;
    started: boolean;
    to: number | null;
  };
  let drag: DragState | null = null;
  let frame = 0;
  // `grid` identifies the run: the tag key of a section, or null for the ungrouped grid.
  let liftedTile = $state<{ grid: string | null; index: number; dx: number; dy: number } | null>(null);
  let marker = $state<{ left: number; top: number; width: number; height: number } | null>(null);
  let liveAnnouncement = $state('');

  function gripPress(e: PointerEvent, run: HostTile[], from: number, grid: string | null): void {
    const handle = e.currentTarget as HTMLElement;
    const cards = handle.closest<HTMLElement>('[data-cards]');
    if (e.button !== 0 || drag || !cards) return;
    e.preventDefault(); // prevents text selection
    handle.setPointerCapture(e.pointerId);
    const scrollHost = nearestScroller(cards);
    drag = {
      run,
      grid,
      from,
      pointerId: e.pointerId,
      handle,
      cards,
      scrollHost,
      x0: e.clientX,
      y0: e.clientY,
      scroll0: scrollHost.scrollTop,
      x: e.clientX,
      y: e.clientY,
      started: false,
      to: null
    };
  }

  function gripDrag(e: PointerEvent): void {
    if (e.pointerId !== drag?.pointerId) return;
    drag.x = e.clientX;
    drag.y = e.clientY;
    if (!drag.started) {
      // A small threshold stops a simple press from lifting the card.
      if (Math.hypot(drag.x - drag.x0, drag.y - drag.y0) < 4) return;
      drag.started = true;
      frozen = visibleNow($hostTiles).map((c) => c.host);
      frame = requestAnimationFrame(autoScrollEdge);
    }
    track();
  }

  function gripRelease(e: PointerEvent): void {
    if (e.pointerId !== drag?.pointerId) return;
    if (drag.started) {
      drag.x = e.clientX;
      drag.y = e.clientY;
      track();
      suppressNextClick();
      const { run, from, to } = drag;
      if (to !== null && to !== from) applyMove(run, from, to);
    }
    finishDrag();
  }

  function finishDrag(): void {
    if (!drag) return;
    cancelAnimationFrame(frame);
    if (drag.handle.hasPointerCapture(drag.pointerId)) drag.handle.releasePointerCapture(drag.pointerId);
    drag = null;
    frozen = null;
    liftedTile = null;
    marker = null;
  }

  // The liftedTile card tracks the pointer, scrolling included; the marker displays the landing gap.
  function track(): void {
    if (!drag) return;
    const d = drag;
    liftedTile = {
      grid: d.grid,
      index: d.from,
      dx: d.x - d.x0,
      dy: d.y - d.y0 + d.scrollHost.scrollTop - d.scroll0
    };
    const drop = resolveDropSlot(d.cards, d.from, d.x, keepInsideScroller(d.scrollHost, d.y));
    d.to = drop?.to ?? null;
    marker = drop && drop.to !== d.from ? drop.marker : null;
  }

  function autoScrollEdge(): void {
    if (!drag) return;
    if (!drag.handle.isConnected) return finishDrag();
    const step = autoScrollDelta(drag.scrollHost, drag.cards, drag.y);
    if (step) {
      drag.scrollHost.scrollTop += step;
      track();
    }
    frame = requestAnimationFrame(autoScrollEdge);
  }

  function applyMove(run: HostTile[], from: number, to: number): void {
    fleetView.setOrder(moveTile(visibleNow($hostTiles), run, from, to, tileKey));
    liveAnnouncement = `${run[from].host.name} moved to position ${to + 1} of ${run.length}`;
  }

  // Reordering by keyboard on the grip; focus goes with the card to its new position.
  async function gripKeyboard(e: KeyboardEvent, run: HostTile[], from: number): Promise<void> {
    const last = run.length - 1;
    const keys: Record<string, number> = {
      ArrowUp: from - 1,
      ArrowLeft: from - 1,
      ArrowDown: from + 1,
      ArrowRight: from + 1,
      Home: 0,
      End: last
    };
    const to = keys[e.key];
    if (to === undefined || drag) return;
    e.preventDefault();
    if (to < 0 || to > last || to === from) return;
    const cards = (e.currentTarget as HTMLElement).closest('[data-cards]');
    applyMove(run, from, to);
    await tick();
    cards?.querySelectorAll<HTMLElement>('[data-grip]')[to]?.focus();
  }

  onDestroy(finishDrag);

  const message = (e: unknown): string => (e instanceof Error ? e.message : String(e));

  // Trigger an instant metric poll of all hosts, used by both the
  // refresh button and the `r` hotkey. The command returns ahead of the
  // new metrics (they arrive through `sample-arrived` events), so a short minimum
  // spin makes the click/keypress visibly acknowledged.
  let reloading = $state(false);
  async function refresh(): Promise<void> {
    if (reloading) return;
    reloading = true;
    try {
      await pollNow();
    } catch (e) {
      faultBanner.set(message(e));
    }
    setTimeout(() => (reloading = false), 500);
  }

  // Dashboard hotkeys: `r` refreshes the metrics, `g` toggles group-by-tag.
  // This listener exists just while the dashboard is mounted (the selector unmounts if
  // a session is active), so it can never reach terminal input.
  function handleKey(e: KeyboardEvent): void {
    if (drag) {
      if (e.key === 'Escape') {
        e.preventDefault();
        finishDrag();
      }
      return;
    }
    if (isReloadKey(e)) {
      e.preventDefault();
      void refresh();
    } else if (isGroupKey(e)) {
      e.preventDefault();
      void toggleGroupMode();
    }
  }

  // Regrouping rebuilds all the cards, so return focus to the same control of the same
  // host. In the DOM, cards follow screen order, folded sections included.
  async function toggleGroupMode(): Promise<void> {
    const shown = (): HostTile[] => ($fleetView.groupByTag ? groups.flatMap((g) => g.cards) : visibleTiles);
    const tileNodes = (): HTMLElement[] => [...document.querySelectorAll<HTMLElement>('[data-card]')];
    const focused = document.activeElement;
    const tileNode = focused?.closest<HTMLElement>('[data-card]');
    const host = tileNode && shown()[tileNodes().indexOf(tileNode)]?.host;
    const control = tileNode
      ? [...tileNode.querySelectorAll('button')].indexOf(focused as HTMLButtonElement)
      : -1;
    fleetView.toggleGroupByTag();
    if (!host) return;
    await tick();
    const next = tileNodes()[shown().findIndex((c) => c.host === host)];
    const target = next?.querySelectorAll('button')[control];
    target?.focus();
    // The card is hidden by a folded section: focus its header instead.
    if (target && document.activeElement !== target) {
      next?.closest('section')?.querySelector<HTMLElement>('h2 button')?.focus();
    }
  }

  // Save an add/edit, then reload so the merged cache + pollers take it in
  // (`rescan_inventory` broadcasts `inventory-loaded`). Thrown errors propagate to the editor, so
  // a failed save shows up inline and the form stays open.
  async function submit(input: HostDraftPayload, previousName: string | undefined): Promise<void> {
    // Adding: reject a name that is already used (saving would silently overwrite it). An
    // edit retains its name (the name field is immutable,), so a collision is impossible.
    if (!previousName && get(inventory).some((h) => h.name === input.name)) {
      throw new Error(`A host named "${input.name}" already exists`);
    }
    await storeHost(input);
    await reloadInventory();
    modal = null;
  }

  // Host-first automatic key-setup, after the confirm modal is accepted.
  // Show the progress panel right away, then start the backend flow; its progress/outcome come as `key-setup-*` events.
  // If it rejects synchronously (unknown host), the panel closes and the error is surfaced.
  async function installKey(host: HostPayload): Promise<void> {
    startInstall(host.name);
    try {
      await startKeyInstall(host.name);
    } catch (e) {
      clearInstall();
      faultBanner.set(message(e));
    }
  }

  function confirmKeyInstall(host: HostPayload): void {
    modal = null;
    void installKey(host);
  }

  // The result comes in as `forward-state-changed`; only a rejected command ends up here.
  async function switchTunnel(name: string, running: boolean): Promise<void> {
    try {
      await (running ? stopTunnel(name) : startTunnel(name));
    } catch (e) {
      faultBanner.set(message(e));
    }
  }

  async function confirmRemoval(name: string): Promise<void> {
    try {
      await removeHost(name);
      await reloadInventory();
    } catch (e) {
      faultBanner.set(message(e));
    }
    modal = null;
  }

  // The menu of each card requires an id of its own for the invoker; hosts are the identity.
  const menuIds = new WeakMap<HostPayload, string>();
  let menuCount = 0;
  function menuId(host: HostPayload): string {
    let id = menuIds.get(host);
    if (!id) menuIds.set(host, (id = `tile-menu-${++menuCount}`));
    return id;
  }

  const stateLabel = (card: HostTile): string =>
    card.overall === 'ok'
      ? $tr('status.online')
      : card.overall === 'warn' || card.overall === 'crit'
        ? $tr('status.alert')
        : card.offline || card.overall === 'off'
          ? $tr('status.offline')
          : $tr('status.checking');

  // Two columns once the width is comfortable, one under it (and in list layout) — a container
  // query would be excessive: the grid takes up the entire page.
  const gridColumns = $derived(
    $fleetView.layout === 'list'
      ? 'grid-cols-1'
      : '[grid-template-columns:repeat(auto-fill,minmax(min(100%,26rem),1fr))]'
  );

  const iconButtonClass =
    'grid size-8 place-items-center text-muted transition hover:bg-selected hover:text-fg ' +
    'focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-focus';
  const tileButton =
    'flex h-9 flex-1 items-center justify-center gap-2 border border-line-strong text-[13px] font-semibold ' +
    'text-fg transition hover:bg-accent hover:text-accent-fg focus-visible:outline-2 ' +
    'focus-visible:outline-offset-1 focus-visible:outline-focus';

  const STATUS_SEGMENTS: { id: StatusFilter; label: string }[] = [
    { id: 'all', label: 'All' },
    { id: 'online', label: 'Online' },
    { id: 'alert', label: 'Alert' },
    { id: 'offline', label: 'Offline' }
  ];
</script>

<svelte:window onkeydown={handleKey} />

<section class="min-h-full px-6 pb-8 pt-5">
  <h1 class="sr-only">{$tr('dashboard.title')}</h1>

  <div class="mb-5 flex flex-wrap items-center gap-3">
    <div class="seg-group" role="group" aria-label={$tr('dashboard.statusFilter')}>
      {#each STATUS_SEGMENTS as segment (segment.id)}
        <button
          type="button"
          class="seg"
          aria-pressed={statusFilter === segment.id}
          onclick={() => (statusFilter = segment.id)}
        >
          {segment.label}
        </button>
      {/each}
    </div>

    <div class="relative flex min-w-0 max-w-xs flex-1 items-center">
      <span class="pointer-events-none absolute start-3 text-faint"><Icon name="search" size={14} /></span>
      <input
        bind:this={searchField}
        bind:value={query}
        type="search"
        placeholder="Search hosts…"
        aria-label="Search hosts"
        autocomplete="off"
        class="h-9 w-full border border-line bg-surface ps-9 pe-3 text-[13px] text-fg outline-hidden placeholder:text-faint focus-visible:border-line-strong focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-focus"
        onkeydown={(e) => {
          if (e.key === 'Escape' && query) {
            e.preventDefault();
            query = '';
          }
        }}
      />
    </div>

    <div class="ms-auto flex items-center gap-2">
      <button type="button" class="ctl px-3" onclick={() => (modal = { kind: 'add' })}>
        <Icon name="plus" size={14} />
        {$tr('dashboard.addHost')}
      </button>
      <!-- Trigger an instant metric refresh for all hosts (also the `r` hotkey). -->
      <button
        type="button"
        class="ctl"
        title="{$tr('dashboard.refresh')} (R)"
        aria-label={$tr('dashboard.refresh')}
        disabled={reloading}
        onclick={() => refresh()}
      >
        <span class="inline-flex {reloading ? 'animate-spin' : ''}">
          <Icon name="refresh" size={15} />
        </span>
      </button>
      <div class="seg-group" role="group" aria-label={$tr('dashboard.layout')}>
        <button
          type="button"
          class="seg px-2.5"
          aria-pressed={$fleetView.layout === 'grid'}
          title={$tr('dashboard.layoutGrid')}
          aria-label={$tr('dashboard.layoutGrid')}
          onclick={() => fleetView.setLayout('grid')}
        >
          <Icon name="dashboard" size={15} />
        </button>
        <button
          type="button"
          class="seg px-2.5"
          aria-pressed={$fleetView.layout === 'list'}
          title={$tr('dashboard.layoutList')}
          aria-label={$tr('dashboard.layoutList')}
          onclick={() => fleetView.setLayout('list')}
        >
          <Icon name="rows" size={15} />
        </button>
      </div>
      <button
        type="button"
        class="ctl relative"
        title="View options"
        aria-label="View options"
        aria-haspopup="dialog"
        commandfor="view-options"
        command="toggle-popover"
      >
        <Icon name="layers" size={15} />
        {#if viewDirty}
          <span class="absolute end-1 top-1 size-2 rounded-full bg-accent ring-2 ring-surface"></span>
        {/if}
      </button>
      <div
        bind:this={viewPopup}
        id="view-options"
        popover="auto"
        role="dialog"
        aria-label="View options"
        class="menu w-72 space-y-4 !p-4"
        ontoggle={focusFirst}
      >
        <div class="flex items-center justify-between gap-4">
          <div class="min-w-0">
            <p class="text-sm">{$tr('dashboard.groupByTag')}</p>
            <p class="text-xs text-muted">{$tr('dashboard.groupByTagHint')}</p>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={$fleetView.groupByTag}
            aria-label={$tr('dashboard.groupByTag')}
            title="{$tr('dashboard.groupByTag')} (G)"
            onclick={() => fleetView.toggleGroupByTag()}
            class="relative h-6 w-11 shrink-0 border border-line-strong transition focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-focus {$fleetView.groupByTag
              ? 'bg-accent'
              : 'bg-surface-inset'}"
          >
            <span
              class="absolute top-0.5 h-4 w-4 bg-surface transition-[left] {$fleetView.groupByTag
                ? 'left-[1.5rem] !bg-accent-fg'
                : 'left-0.5 !bg-muted'}"
            ></span>
          </button>
        </div>
        <div class="border-t border-line pt-4">
          <p id="dashboard-sort-label" class="mb-2 text-sm">{$tr('dashboard.sort')}</p>
          <div
            role="radiogroup"
            aria-labelledby="dashboard-sort-label"
            tabindex="-1"
            class="seg-group w-full"
            onkeydown={handleSortKey}
          >
            {#each SORT_CHOICES as option (option.id)}
              {const on = $derived($fleetView.sort === option.id)}
              <button
                type="button"
                role="radio"
                aria-checked={on}
                tabindex={on ? 0 : -1}
                class="seg flex-1"
                onclick={() => fleetView.setSort(option.id)}
              >
                {option.label}
              </button>
            {/each}
          </div>
          <p class="mt-2 text-xs text-muted">{$tr('dashboard.sortHint')}</p>
        </div>
      </div>
    </div>
  </div>

  {#if $hostTiles.length === 0}
    <div class="flex flex-col items-center justify-center gap-2 py-20 text-center">
      <p class="font-medium">{$tr('dashboard.emptyTitle')}</p>
      <p class="text-sm text-muted">{$tr('dashboard.emptyHint')}</p>
      <button type="button" class="ctl mt-2 px-3" onclick={() => (modal = { kind: 'add' })}>
        <Icon name="plus" size={14} />
        {$tr('dashboard.addHost')}
      </button>
    </div>
  {:else if visibleTiles.length === 0}
    <div class="flex flex-col items-center justify-center gap-2 py-20 text-center">
      <p class="text-sm text-muted">{$tr('dashboard.emptyFilteredTitle')}</p>
    </div>
  {:else if $fleetView.groupByTag}
    <div class="flex flex-col gap-6">
      {#each groups as group, g (group.tag ?? '')}
        {const key = $derived(group.tag ?? '')}
        {const open = $derived(filtering || !$fleetView.collapsed.includes(key))}
        <section aria-label="{group.tag ?? 'Untagged'} hosts">
          <h2 class="mb-3">
            <button
              type="button"
              class="flex w-full items-center gap-2 rounded-sm text-left focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus"
              aria-expanded={open}
              aria-controls="dashboard-section-{g}"
              disabled={filtering}
              onclick={() => fleetView.toggleCollapsed(key)}
            >
              <span class="inline-flex text-faint transition-transform {open ? '' : '-rotate-90'}">
                <Icon name="chevron" size={14} />
              </span>
              <span class="truncate text-sm font-semibold {group.tag === null ? 'italic text-muted' : ''}">
                {group.tag ?? 'Untagged'}
              </span>
              <span class="text-xs tabular-nums text-faint">{group.cards.length}</span>
              <span class="flex-1 border-t border-line"></span>
            </button>
          </h2>
          <div id="dashboard-section-{g}" data-cards class="{open ? 'grid' : 'hidden'} gap-4 {gridColumns}">
            {#each group.cards as card, i (card.host)}
              {@render serverCard(card, group.cards, i, key)}
            {/each}
          </div>
        </section>
      {/each}
    </div>
  {:else}
    <div data-cards class="grid gap-4 {gridColumns}">
      {#each visibleTiles as card, i (card.host)}
        {@render serverCard(card, visibleTiles, i, null)}
      {/each}
    </div>
  {/if}

  <p id="dashboard-reorder-help" class="sr-only">
    DragState, or press the arrow keys, Home or End, to move the card.
  </p>
  <p class="sr-only" aria-live="polite">{liveAnnouncement}</p>
  {#if marker}
    <div
      class="pointer-events-none fixed z-30 rounded-sm bg-accent"
      style:left="{marker.left}px"
      style:top="{marker.top}px"
      style:width="{marker.width}px"
      style:height="{marker.height}px"
    ></div>
  {/if}
</section>

<!-- `run` is the section of the card (or the whole grid), inside which a reorder remains. -->
{#snippet serverCard(card: HostTile, run: HostTile[], i: number, grid: string | null)}
  {const lift = $derived(
    liftedTile && liftedTile.grid === grid && liftedTile.index === i ? liftedTile : null
  )}
  {const hue = $derived(tileHue(card.host.name))}
  {const menu = $derived(menuId(card.host))}
  {const tag = $derived(card.host.tags[0]?.trim())}
  <div
    data-card
    class="group/card relative {lift ? 'z-20 opacity-90' : ''}"
    style:transform={lift ? `translate(${lift.dx}px, ${lift.dy}px)` : undefined}
  >
    <article
      class="flex h-full flex-col gap-4 border bg-surface p-4 {lift
        ? 'border-line-strong shadow-soft'
        : 'border-line'}"
    >
      <div class="flex items-start gap-4">
        <!-- A steady colour for each host together with its initials: the card's identity at a glance. -->
        <div
          class="grid size-16 shrink-0 place-items-center overflow-hidden text-xl font-extrabold tracking-wide {card
            .host.icon
            ? 'bg-surface-inset'
            : 'text-bg'}"
          style:background-color={card.host.icon ? undefined : `var(--hue-${hue})`}
          aria-hidden="true"
        >
          {#if card.host.icon}
            <img src={card.host.icon} alt="" class="size-full object-contain p-1" draggable="false" />
          {:else}
            {tileInitials(card.host.name)}
          {/if}
        </div>

        <div class="min-w-0 flex-1">
          <div class="flex min-w-0 items-center gap-2">
            <StatusDot status={card.overall} size={9} label="{card.host.name} status" />
            <h3 class="flex min-w-0 items-baseline gap-1.5 text-base font-bold">
              <span class="truncate" title={card.host.name}>{card.host.name}</span>
              {#if tag}
                <span class="shrink-0 truncate" style:color="var(--hue-{hue})" title={tag}>{tag}</span>
              {/if}
            </h3>
          </div>
          <div class="mt-1 truncate font-mono text-[13px] text-muted">
            {card.host.user}@{shownHost(card.host.hostname, $privacyMode)}:{card.host.port}
          </div>
          <div class="mt-1.5 flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 text-xs">
            {#if card.host.source === 'sshConfig'}
              <span
                class="text-faint"
                title="Imported from ~/.ssh/config — editing saves your own copy, which takes priority"
              >
                ssh config
              </span>
            {/if}
            <!-- Reflects the auth state: a shield when password login is off; "Password on"
                 if Vortyx SSH set up the key but the server still accepts passwords (it offers
                 the re-run); otherwise a plain key badge. -->
            {#if card.host.passwordAuthDisabled === true}
              <span
                class="inline-flex items-center gap-1 text-faint"
                role="img"
                title="Key login only"
                aria-label="Key login only"
              >
                <Icon name="shield" size={11} />
              </span>
            {:else if card.host.passwordAuthDisabled === false}
              <button
                type="button"
                class="inline-flex items-center gap-1 border border-status-warn px-1.5 py-0.5 text-[10px] text-status-warn hover:bg-surface-inset"
                title="Key login works, but the server still accepts passwords. Turn off password login…"
                onclick={() => (modal = { kind: 'keySetup', host: card.host, rerun: true })}
              >
                Password on
              </button>
            {:else if card.host.hasKey}
              <span class="inline-flex items-center gap-1 text-faint" title="Key authentication configured">
                <Icon name="key" size={11} />
                key
              </span>
            {/if}
            <span class="ms-auto font-semibold" style:color={healthToken(card.overall)}>
              {stateLabel(card)}
            </span>
          </div>
        </div>

        <div class="-me-1 -mt-1 flex shrink-0 items-center">
          <button
            type="button"
            data-grip
            class="{iconButtonClass} touch-none focus-visible:opacity-100 group-hover/card:opacity-100 {lift
              ? 'cursor-grabbing opacity-100'
              : 'cursor-grab opacity-0'}"
            title="Drag to reorder"
            aria-label="Move {card.host.name}"
            aria-describedby="dashboard-reorder-help"
            onpointerdown={(e) => gripPress(e, run, i, grid)}
            onpointermove={gripDrag}
            onpointerup={gripRelease}
            onpointercancel={finishDrag}
            onlostpointercapture={finishDrag}
            onkeydown={(e) => gripKeyboard(e, run, i)}
          >
            <Icon name="grip" size={14} />
          </button>
          <button
            type="button"
            class="ctl size-8 min-w-0 border-line-strong px-0"
            title={$tr('dashboard.moreActions', { name: card.host.name })}
            aria-label={$tr('dashboard.moreActions', { name: card.host.name })}
            aria-haspopup="menu"
            commandfor={menu}
            command="toggle-popover"
          >
            <Icon name="more" size={16} />
          </button>
          <div
            id={menu}
            popover="auto"
            role="menu"
            aria-label={$tr('dashboard.moreActions', { name: card.host.name })}
            class="menu"
            tabindex="-1"
            onbeforetoggle={placeUnderTrigger}
            ontoggle={focusFirstItem}
            onkeydown={stepMenu}
          >
            <!-- Key setup remains manual-only although edit no longer is: it writes
                 `key_setup_date`/`password_auth_disabled` via `save_hosts`, which
                 retains manual entries only — for an import that result would be lost.
                 First adopt the host, then set up its key. -->
            <button
              type="button"
              role="menuitem"
              class="menu-item"
              aria-label={$tr('dashboard.editHost', { name: card.host.name })}
              onclick={(e) => pick(e, () => (modal = { kind: 'edit', host: card.host }))}
            >
              <Icon name="edit" size={14} />
              {$tr('common.edit')}
            </button>
            {#if card.host.source === 'manual' && !card.host.hasKey}
              <button
                type="button"
                role="menuitem"
                class="menu-item"
                aria-label={$tr('dashboard.setupKey', { name: card.host.name })}
                onclick={(e) => pick(e, () => (modal = { kind: 'keySetup', host: card.host, rerun: false }))}
              >
                <Icon name="key" size={14} />
                {$tr('dashboard.setupKeyShort')}
              </button>
            {/if}
            {#if card.host.source === 'manual'}
              <button
                type="button"
                role="menuitem"
                class="menu-item text-status-crit"
                aria-label={$tr('dashboard.removeHostEntry', { name: card.host.name })}
                onclick={(e) => pick(e, () => (modal = { kind: 'delete', host: card.host }))}
              >
                <Icon name="trash" size={14} />
                {$tr('common.delete')}
              </button>
            {/if}
          </div>
        </div>
      </div>

      <!-- Either reachability, live metrics, or an offline state -->
      {#if card.reachability}
        <div
          class="bg-surface-inset px-3 py-3 text-center text-xs"
          style="color: {healthToken(card.overall)};"
        >
          {card.reachability}{card.host.monitorPort ? ` · port ${card.host.monitorPort}` : ''}
        </div>
      {:else if card.offline}
        <div class="bg-surface-inset px-3 py-3 text-center text-xs text-faint">offline</div>
      {:else}
        <div class="space-y-2">
          {#each card.metricRows as row (row.label)}
            <div class="flex items-center gap-3">
              <span class="w-9 shrink-0 text-[11px] uppercase tracking-wider text-faint">{row.label}</span>
              <div class="h-1.5 flex-1 overflow-hidden bg-surface-inset">
                {#if row.percent != null}
                  <div
                    class="h-full"
                    style="width: {Math.min(row.percent, 100)}%; background-color: {healthToken(row.status)};"
                  ></div>
                {/if}
              </div>
              <span
                class="w-10 shrink-0 text-right text-xs tabular-nums {row.percent == null
                  ? 'text-faint'
                  : 'text-muted'}"
              >
                {row.percent != null ? `${Math.round(row.percent)}%` : '—'}
              </span>
            </div>
          {/each}
        </div>

        {#if card.uptime || card.osInfo}
          <div class="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted">
            {#if card.uptime}<span>up {card.uptime}</span>{/if}
            {#if card.uptime && card.osInfo}<span class="text-faint">·</span>{/if}
            {#if card.osInfo}<span class="min-w-0 truncate">{card.osInfo}</span>{/if}
          </div>
        {/if}

        {#if card.topProcesses.length}
          <ul class="space-y-1">
            {#each card.topProcesses as proc, p (p)}
              <li class="flex items-center justify-between gap-3 text-xs">
                <span class="min-w-0 truncate font-mono text-muted">{proc.name}</span>
                <span class="shrink-0 tabular-nums text-faint">{Math.round(proc.cpuPercent)}%</span>
              </li>
            {/each}
          </ul>
        {/if}
      {/if}

      <!-- The reason it is down. It may name hosts and addresses, so streamer mode hides it from the screen.
           Selectable: a refused host key includes a command to copy. -->
      {#if card.failure}
        <p class="select-text break-words text-xs text-status-crit">
          {$privacyMode ? 'Details hidden in streamer mode' : card.failure}
        </p>
      {/if}

      <!-- Services that were detected -->
      {#if card.detectedServices.length}
        <div class="flex flex-wrap gap-1.5">
          {#each card.detectedServices as service (service.kind)}
            <Chip>{service.detail ? `${service.name} · ${service.detail}` : service.name}</Chip>
          {/each}
        </div>
      {:else if card.servicesError}
        <div class="text-xs text-faint">Service scan unavailable</div>
      {/if}

      <!-- Port forwarding: a single tunnel for each host carries all forwards. -->
      {#if card.tunnel}
        {const tunnel = $derived(card.tunnel)}
        <div class="space-y-2 border-t border-line pt-3">
          <div class="flex items-center gap-2">
            <span class="text-faint"><Icon name="tunnel" size={13} /></span>
            <StatusDot status={tunnel.dot} size={7} label="{card.host.name} tunnel {tunnel.label}" />
            <span class="text-xs text-muted">{tunnel.label}</span>
            {#if tunnel.autostart}
              <span class="shrink-0 text-[10px] text-faint" title="Starts when Vortyx SSH opens">auto</span>
            {/if}
            <button
              type="button"
              class="ctl ms-auto h-7 px-2 text-xs"
              title="{tunnel.running ? 'Stop' : 'Start'} the tunnel to {card.host.name}"
              aria-label="{tunnel.running ? 'Stop' : 'Start'} the tunnel to {card.host.name}"
              onclick={() => switchTunnel(card.host.name, tunnel.running)}
            >
              <Icon name={tunnel.running ? 'close' : 'play'} size={12} />
              {tunnel.running ? 'Stop' : 'Start'}
            </button>
          </div>
          <ul class="space-y-1">
            {#each tunnel.forwards as forward, f (f)}
              <li class="flex min-w-0 items-center gap-1.5 font-mono text-xs text-muted">
                <span class="truncate">{tunnelListenLabel(forward, $privacyMode)}</span>
                <span class="shrink-0 text-faint">→</span>
                <span class="truncate">{tunnelTargetLabel(forward, $privacyMode)}</span>
              </li>
            {/each}
          </ul>
          <!-- The reason mentions hosts and addresses, so streamer mode hides it from the screen. -->
          {#if tunnel.message}
            <p class="break-words text-xs {tunnel.running ? 'text-faint' : 'text-status-crit'}">
              {$privacyMode ? 'Details hidden in streamer mode' : tunnel.message}
            </p>
          {/if}
        </div>
      {/if}

      <!-- Host-first spawn: either a shell or the file browser, via the shared spawn path. -->
      <div class="mt-auto flex gap-2">
        {#each TILE_ACTIONS as action (action.id)}
          <button
            type="button"
            class={tileButton}
            title="{action.label} on {card.host.name}"
            aria-label={$tr(action.id === 'sh' ? 'dashboard.connectTo' : 'dashboard.browseFiles', {
              name: card.host.name
            })}
            onclick={() => openSessionTab(action.kind, card.host.name)}
          >
            <Icon name={action.kind} size={14} />
            {$tr(action.id === 'sh' ? 'dashboard.connect' : 'dashboard.files')}
          </button>
        {/each}
      </div>
    </article>
  </div>
{/snippet}

{#if modal?.kind === 'add'}
  <HostEditor mode="add" initial={blankHostForm()} onSubmit={submit} onCancel={() => (modal = null)} />
{:else if modal?.kind === 'edit'}
  {const host = $derived(modal.host)}
  <HostEditor
    mode="edit"
    initial={hostToForm(host)}
    previousName={host.name}
    imported={host.source === 'sshConfig'}
    onSubmit={submit}
    onCancel={() => (modal = null)}
  />
{:else if modal?.kind === 'keySetup'}
  {const host = $derived(modal.host)}
  <KeySetupConfirm
    {host}
    rerun={modal.rerun}
    onConfirm={() => confirmKeyInstall(host)}
    onCancel={() => (modal = null)}
  />
{:else if modal?.kind === 'delete'}
  {const host = $derived(modal.host)}
  <Modal label={$tr('dashboard.deleteTitle')} onClose={() => (modal = null)}>
    <div class="space-y-3 px-5 py-4">
      <h2 class="text-sm font-semibold">{$tr('dashboard.deleteTitle')}</h2>
      <p class="text-sm text-muted">
        {$tr('dashboard.deleteConfirm', { name: host.name })}
      </p>
      <div class="flex justify-end gap-2 pt-1">
        <Button variant="ghost" onclick={() => (modal = null)}>{$tr('common.cancel')}</Button>
        <Button variant="primary" onclick={() => confirmRemoval(host.name)}>{$tr('common.delete')}</Button>
      </div>
    </div>
  </Modal>
{/if}
