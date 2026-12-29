<script lang="ts">
  // Both the ⌘K overlay and the host-picker, a single component with two modes. Navigator:
  // switch to an open session, open a host (default: a shell), or run a command. Picker: give a chosen host back to its caller (the spawner buttons).
  // Designed keyboard-first — type to filter, ↑/↓ to move, ↵ to select, esc to dismiss.
  import { tick } from 'svelte';
  import { Icon, StatusDot } from '#lib/ui/index.ts';
  import {
    commandSearch,
    searchEntries,
    entriesSignature,
    stepIndex,
    hostDotStatus
  } from '#lib/app/commandSearch.ts';
  import { inventory } from '#lib/features/fleet/inventory.ts';
  import { linkStates } from '#lib/features/fleet/linkStates.ts';
  import { tabs, tabLabel, tabStatusDot } from '#lib/app/tabs.ts';
  import { activeTarget } from '#lib/app/activeTarget.ts';
  import { openSessionTab } from '#lib/app/tabNav.ts';
  import { privacyMode, shownHost } from '#lib/shared/privacy.ts';
  import { isSearchChord, privacyChordLabel } from '#lib/app/chords.ts';

  let queryField = $state<HTMLInputElement>();
  let resultList = $state<HTMLUListElement>();
  let query = $state('');
  let selected = $state(0);

  const items = $derived(searchEntries($commandSearch.mode, $inventory, $tabs, query));
  // Key over the result set that is stable by value: a background status flip (same
  // ids, new objects) leaves it unchanged, so the reset effect below can ignore those
  // (see the effect).
  const entriesKey = $derived(entriesSignature(items));
  const leadTabIdx = $derived(items.findIndex((it) => it.kind === 'session'));
  const leadHostIdx = $derived(items.findIndex((it) => it.kind === 'host'));
  const leadActionIdx = $derived(items.findIndex((it) => it.kind === 'command'));

  const placeholder = $derived(
    $commandSearch.mode === 'pickHost' ? 'Pick a host…' : 'Search hosts, sessions and commands…'
  );
  // Since the navigator always lists its commands, only a query is able to empty it.
  const nothingFoundText = $derived(
    $commandSearch.mode === 'pickHost'
      ? query
        ? 'No matching hosts.'
        : 'No hosts configured.'
      : 'No matches.'
  );

  // Focus comes back here once the overlay closes, so a keyboard user does not end up on
  // <body> after choosing a host.
  let returnFocus: HTMLElement | null = null;

  // When opening: remember the trigger, empty the query, focus the input. When closing: give
  // focus back. It also re-runs on a mode switch, because the store emits a new object.
  $effect(() => {
    if ($commandSearch.open) {
      // Capture only once per open session, so that a mode switch cannot overwrite the
      // trigger with the palette's own input.
      returnFocus ??= document.activeElement as HTMLElement | null;
      query = '';
      selected = 0;
      void tick().then(() => queryField?.focus());
    } else if (returnFocus) {
      if (returnFocus.isConnected) returnFocus.focus();
      returnFocus = null;
    }
  });

  // Put the highlight back on the top match each time the result *set* changes — typing, a
  // mode switch, a row added/removed/reordered — so arrow-nav and Enter never aim at a
  // stale row. It depends on the signature, not on `items`: a background status flip
  // re-derives `items` (a new array) but not the signature, so the selection no longer jumps.
  $effect(() => {
    void entriesKey;
    selected = 0;
  });

  // Make sure the highlighted row stays visible while arrow-nav moves it.
  $effect(() => {
    resultList?.querySelector<HTMLElement>(`[data-index="${selected}"]`)?.scrollIntoView({
      block: 'nearest'
    });
  });

  function pickEntry(i: number): void {
    const item = items[i];
    if (!item) return;
    if (item.kind === 'session') {
      activeTarget.activateSession(item.session.id);
      commandSearch.close();
    } else if (item.kind === 'command') {
      privacyMode.toggle();
      commandSearch.close();
    } else if ($commandSearch.mode === 'pickHost') {
      commandSearch.choose(item.host);
    } else {
      // Default navigator action for a host: open a shell (the main connect path).
      openSessionTab('terminal', item.host.name);
      commandSearch.close();
    }
  }

  // Chromium fires mousemove again when the list scrolls beneath a motionless pointer, which
  // would pull the highlight back during arrow-nav. Only a genuine move (different
  // coordinates) may drive the selection.
  let pointer = { x: -1, y: -1 };
  function pointerOver(e: MouseEvent, i: number): void {
    if (e.clientX === pointer.x && e.clientY === pointer.y) return;
    pointer = { x: e.clientX, y: e.clientY };
    selected = i;
  }

  function handleKey(e: KeyboardEvent): void {
    if (isSearchChord(e)) {
      // ⌘K toggles: opens the navigator if closed, dismisses it if already open.
      e.preventDefault();
      if ($commandSearch.open) commandSearch.close();
      else commandSearch.open();
      return;
    }
    if (!$commandSearch.open) return;
    // Enter/Escape that confirm or cancel an IME composition have to reach the input, and
    // Home/End/←/→ belong to the search field's caret — the list is driven only by ↑/↓,
    // Enter and Escape.
    if (e.isComposing) return;
    switch (e.key) {
      case 'Escape':
        e.preventDefault();
        commandSearch.close();
        break;
      case 'ArrowDown':
        e.preventDefault();
        selected = stepIndex(selected, 1, items.length);
        break;
      case 'ArrowUp':
        e.preventDefault();
        selected = stepIndex(selected, -1, items.length);
        break;
      case 'Enter':
        e.preventDefault();
        pickEntry(selected);
        break;
    }
  }

  // Native modal: the browser renders the page inert, traps focus and restores it.
  const modal = (sheet: HTMLDialogElement): void => {
    if (!sheet.open) sheet.showModal();
  };
  const outside = (e: PointerEvent, sheet: HTMLDialogElement): boolean => {
    const box = sheet.getBoundingClientRect();
    return e.clientX < box.left || e.clientX > box.right || e.clientY < box.top || e.clientY > box.bottom;
  };
  let pressedOutside = false;

  const entryClass = 'flex w-full items-center gap-3 rounded-sm px-3 py-2 text-left text-sm transition';
  const entryState = (active: boolean): string =>
    active ? 'bg-accent text-accent-fg' : 'text-muted hover:bg-surface-inset hover:text-fg';
  const groupHeading = 'px-3 pb-1 pt-2 text-[11px] font-medium uppercase tracking-[0.18em] text-faint';
</script>

<svelte:window onkeydown={handleKey} />

{#if $commandSearch.open}
  <dialog
    {@attach modal}
    class="sheet palette"
    aria-label={$commandSearch.mode === 'pickHost' ? 'Pick a host' : 'Command palette'}
    oncancel={(e) => {
      e.preventDefault();
      commandSearch.close();
    }}
    onpointerdown={(e) => (pressedOutside = outside(e, e.currentTarget))}
    onpointerup={(e) => {
      if (pressedOutside && outside(e, e.currentTarget)) commandSearch.close();
      pressedOutside = false;
    }}
  >
    <div class="flex items-center gap-3 border-b border-line px-4">
      <span class="text-faint"><Icon name="search" /></span>
      <input
        bind:this={queryField}
        bind:value={query}
        type="text"
        {placeholder}
        aria-label={placeholder}
        autocomplete="off"
        spellcheck="false"
        class="w-full bg-transparent py-3.5 text-sm text-fg outline-hidden placeholder:text-faint"
      />
    </div>

    <ul bind:this={resultList} class="max-h-[min(24rem,50vh)] overflow-y-auto p-2">
      {#if items.length === 0}
        <li class="px-3 py-6 text-center text-sm text-muted">{nothingFoundText}</li>
      {:else}
        <!-- Key is the position: the rows hold no state. -->
        {#each items as item, i (i)}
          {#if $commandSearch.mode === 'navigate' && i === leadTabIdx}
            <li class={groupHeading}>Sessions</li>
          {/if}
          {#if $commandSearch.mode === 'navigate' && i === leadHostIdx}
            <li class={groupHeading}>Hosts</li>
          {/if}
          {#if i === leadActionIdx}
            <li class={groupHeading}>Commands</li>
          {/if}
          <li>
            <button
              type="button"
              data-index={i}
              aria-current={selected === i ? 'true' : undefined}
              class="{entryClass} {entryState(selected === i)}"
              onclick={() => pickEntry(i)}
              onmousemove={(e) => pointerOver(e, i)}
            >
              {#if item.kind === 'session'}
                <StatusDot status={tabStatusDot[item.session.status]} />
                <Icon name={item.session.kind} size={16} />
                <span class="min-w-0 flex-1 truncate">{tabLabel(item.session)}</span>
              {:else if item.kind === 'command'}
                <Icon name="eye" size={16} />
                <span class="min-w-0 flex-1 truncate">{item.label}</span>
                <span class="shrink-0 font-mono text-xs {selected === i ? '' : 'text-faint'}">
                  {privacyChordLabel}
                </span>
              {:else}
                <StatusDot status={hostDotStatus($linkStates.get(item.host.name))} />
                <span class="min-w-0 flex-1 truncate font-medium">{item.host.name}</span>
                <span class="shrink-0 truncate font-mono text-xs {selected === i ? '' : 'text-faint'}">
                  {item.host.user}@{shownHost(item.host.hostname, $privacyMode)}
                </span>
              {/if}
            </button>
          </li>
        {/each}
      {/if}
    </ul>

    <div class="flex items-center gap-4 border-t border-line px-4 py-2 font-mono text-[11px] text-faint">
      <span>↑↓ navigate</span>
      <span>↵ select</span>
      <span>esc close</span>
    </div>
  </dialog>
{/if}
