<script lang="ts">
  // Context menu of a live terminal: Copy, Paste and a Snippets item that opens a submenu with
  // the snippets that apply to the host. It stands in for the webview's own menu, which cannot
  // be extended, so the two actions it used to offer are kept here. A snippet that declares
  // parameters first asks for their values in a small dialog. Nothing is run: the caller writes
  // the chosen text at the prompt and leaves Enter to the user.
  import type { RecipePayload } from '#lib/backend/contract.ts';
  import { Button, Icon } from '#lib/ui/index.ts';
  import Modal from '#lib/ui/DialogShell.svelte';
  import { pick, stepMenu, showMenuAt, showSubmenuBeside } from '#lib/ui/menuNav.ts';
  import { recipes } from '#lib/features/recipes/recipes.ts';
  import { getRecipes } from '#lib/backend/gateway.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { recipesForHost, extractPlaceholders, fillPlaceholders } from '#lib/features/recipes/recipeForm.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';

  let {
    hostName,
    anchor,
    canCopy,
    onCopy,
    onPaste,
    onInsert,
    onDone
  }: {
    hostName: string;
    /** Viewport point at which the menu opens, or null while it is closed. */
    anchor: { x: number; y: number } | null;
    /** Whether the terminal has a selection to copy. */
    canCopy: boolean;
    onCopy: () => void;
    onPaste: () => void;
    /** Receives the finished command text to write at the prompt. */
    onInsert: (text: string) => void;
    /** The menu or the parameter dialog finished, whichever way: the terminal takes focus back. */
    onDone: () => void;
  } = $props();

  let menuEl = $state<HTMLElement>();
  let submenuEl = $state<HTMLElement>();
  let snippetsItem = $state<HTMLElement>();
  let submenuOpen = $state(false);
  let asking = $state<RecipePayload | null>(null);
  let values = $state<Record<string, string>>({});

  const offered = $derived(recipesForHost($recipes, hostName));
  const askedParams = $derived(asking ? extractPlaceholders(asking) : []);

  // The snippets are read when the menu opens, not when the terminal does: a terminal never
  // pays for a menu nobody asked for, and the list is current even if a snippet was edited
  // meanwhile. It is a small local file, read well before the submenu can be clicked open.
  async function refresh(): Promise<void> {
    try {
      recipes.set(await getRecipes());
    } catch (e) {
      faultBanner.set(e instanceof Error ? e.message : String(e));
    }
  }

  // Opening is driven by the anchor the terminal supplies; closing is the popover's own.
  $effect(() => {
    const at = anchor;
    if (!at || !menuEl) return;
    // A right-click while the menu is open moves it to the new point.
    if (menuEl.matches(':popover-open')) menuEl.hidePopover();
    void refresh();
    showMenuAt(menuEl, at.x, at.y);
    // Focus moves right away rather than in the asynchronous `toggle` event: until it
    // does, the terminal still has the keyboard, and xterm swallows the Escape that would
    // close the menu.
    menuEl.querySelector<HTMLElement>('.menu-item:not(:disabled)')?.focus();
  });

  function openSubmenu(): void {
    if (!submenuEl || !snippetsItem) return;
    // The popover gives focus back to the element that held it when it closes, so that
    // element has to be the Snippets item, which a click does not always focus.
    snippetsItem.focus();
    showSubmenuBeside(submenuEl, snippetsItem);
    (submenuEl.querySelector<HTMLElement>('.menu-item') ?? submenuEl).focus();
  }

  function closeSubmenu(): void {
    submenuEl?.hidePopover();
    snippetsItem?.focus();
  }

  function onKey(e: KeyboardEvent): void {
    if (e.key === 'ArrowRight' && e.target === snippetsItem) {
      e.preventDefault();
      openSubmenu();
    } else if (e.key === 'ArrowLeft' && submenuEl?.contains(e.target as Node)) {
      e.preventDefault();
      closeSubmenu();
    } else {
      stepMenu(e);
    }
  }

  function choose(snippet: RecipePayload): void {
    // Closing the menu closes the submenu nested in it.
    menuEl?.hidePopover();
    if (extractPlaceholders(snippet).length === 0) {
      onInsert(snippet.command);
      return;
    }
    values = Object.fromEntries(extractPlaceholders(snippet).map((p) => [p, '']));
    asking = snippet;
  }

  function insertFilled(): void {
    if (!asking) return;
    onInsert(fillPlaceholders(asking.command, asking.params, values));
    asking = null;
    onDone();
  }

  function cancelAsking(): void {
    asking = null;
    onDone();
  }

  /** On open, focus the first parameter so the dialog can be filled with the keyboard alone. */
  const focusFirst = (isFirst: boolean) => (node: HTMLInputElement) => {
    if (isFirst) node.focus();
  };

  const field =
    'w-full rounded-sm bg-surface-inset px-3 py-2 text-sm text-fg outline-hidden ' +
    'focus-visible:ring-2 focus-visible:ring-focus placeholder:text-faint';
</script>

<div
  bind:this={menuEl}
  popover="auto"
  role="menu"
  aria-label={$tr('console.menu')}
  class="menu"
  tabindex="-1"
  ontoggle={(e) => {
    // Dismissed without choosing: hand the keyboard back to the terminal. A choice that opens
    // the parameter dialog keeps it until that dialog is done. A menu that was closed only to
    // be shown again somewhere else has nothing to hand back.
    if ((e as ToggleEvent).newState === 'closed' && !asking && !menuEl?.matches(':popover-open')) onDone();
  }}
  onkeydown={onKey}
>
  <button
    type="button"
    role="menuitem"
    class="menu-item"
    disabled={!canCopy}
    onclick={(e) => pick(e, onCopy)}
  >
    <Icon name="copy" size={14} />
    <span class="min-w-0 flex-1 truncate">{$tr('console.copy')}</span>
  </button>
  <button type="button" role="menuitem" class="menu-item" onclick={(e) => pick(e, onPaste)}>
    <Icon name="paste" size={14} />
    <span class="min-w-0 flex-1 truncate">{$tr('console.paste')}</span>
  </button>
  <div role="separator" class="my-1 border-t border-line"></div>
  <button
    bind:this={snippetsItem}
    type="button"
    role="menuitem"
    class="menu-item"
    aria-haspopup="menu"
    aria-expanded={submenuOpen}
    onclick={openSubmenu}
  >
    <Icon name="snippets" size={14} />
    <span class="min-w-0 flex-1 truncate">{$tr('console.snippets')}</span>
    <Icon name="chevron-right" size={14} />
  </button>

  <div
    bind:this={submenuEl}
    popover="auto"
    role="menu"
    aria-label={$tr('console.snippets')}
    class="menu max-w-80"
    tabindex="-1"
    ontoggle={(e) => (submenuOpen = (e as ToggleEvent).newState === 'open')}
  >
    {#if offered.length === 0}
      <p class="px-3 py-2 text-xs text-muted">{$tr('console.noSnippets')}</p>
    {:else}
      {#each offered as snippet (snippet.name)}
        <button
          type="button"
          role="menuitem"
          class="menu-item"
          title={snippet.command}
          onclick={() => choose(snippet)}
        >
          <span class="min-w-0 flex-1 truncate">{snippet.name}</span>
        </button>
      {/each}
    {/if}
  </div>
</div>

{#if asking}
  <Modal label={$tr('snippets.parameters')} onClose={cancelAsking}>
    <form
      class="flex min-h-0 flex-col"
      onsubmit={(e) => {
        e.preventDefault();
        insertFilled();
      }}
    >
      <header class="border-b border-line px-5 py-3.5">
        <h2 class="truncate text-sm font-semibold">{asking.name}</h2>
        <p class="mt-0.5 truncate font-mono text-xs text-faint">{asking.command}</p>
      </header>
      <div class="min-h-0 flex-1 space-y-3 overflow-y-auto px-5 py-4">
        <!-- Key is the position: the core never removes duplicate param names. -->
        {#each askedParams as name, i (i)}
          <label class="block space-y-1 text-xs font-medium text-muted">
            <span class="font-mono">{`{{${name}}}`}</span>
            <input {@attach focusFirst(i === 0)} bind:value={values[name]} class={field} placeholder={name} />
          </label>
        {/each}
      </div>
      <footer class="flex justify-end gap-2 border-t border-line px-5 py-3">
        <Button variant="ghost" onclick={cancelAsking}>{$tr('common.cancel')}</Button>
        <Button variant="primary" type="submit">{$tr('console.insert')}</Button>
      </footer>
    </form>
  </Modal>
{/if}
