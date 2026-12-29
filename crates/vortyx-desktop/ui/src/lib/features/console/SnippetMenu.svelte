<script lang="ts">
  // Snippet picker for a live terminal: a right-click on the terminal opens a menu of the
  // snippets that apply to its host, and choosing one hands it to `onInsert`. A snippet that
  // declares parameters first asks for their values in a small dialog. Nothing is run here:
  // the caller writes the text to the prompt, leaving Enter to the user.
  import { tick } from 'svelte';
  import type { RecipePayload } from '#lib/backend/contract.ts';
  import { Button, Icon } from '#lib/ui/index.ts';
  import Modal from '#lib/ui/DialogShell.svelte';
  import { pick, stepMenu, showMenuAt } from '#lib/ui/menuNav.ts';
  import { recipes } from '#lib/features/recipes/recipes.ts';
  import { getRecipes } from '#lib/backend/gateway.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { recipesForHost, extractPlaceholders, fillPlaceholders } from '#lib/features/recipes/recipeForm.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';

  let {
    hostName,
    anchor,
    onInsert,
    onDone
  }: {
    hostName: string;
    /** Viewport point at which the menu opens, or null while it is closed. */
    anchor: { x: number; y: number } | null;
    /** Receives the finished command text to write at the prompt. */
    onInsert: (text: string) => void;
    /** The menu or the parameter dialog finished, whichever way: the terminal takes focus back. */
    onDone: () => void;
  } = $props();

  let menuEl = $state<HTMLElement>();
  let asking = $state<RecipePayload | null>(null);
  let values = $state<Record<string, string>>({});

  const offered = $derived(recipesForHost($recipes, hostName));
  const askedParams = $derived(asking ? extractPlaceholders(asking) : []);

  // The snippets are read when the menu opens, not when the terminal does: a terminal never
  // pays for a menu nobody asked for, and the list is current even if a snippet was edited
  // meanwhile. The menu waits for that read (a small local file) so it never opens on a stale
  // list, or empty, and so there is an item to hand the focus to.
  async function refresh(): Promise<void> {
    try {
      recipes.set(await getRecipes());
    } catch (e) {
      faultBanner.set(e instanceof Error ? e.message : String(e));
    }
  }

  async function openAt(at: { x: number; y: number }): Promise<void> {
    await refresh();
    await tick();
    // The anchor was cleared or replaced while the list was loading: that request is stale.
    if (anchor !== at || !menuEl || menuEl.matches(':popover-open')) return;
    showMenuAt(menuEl, at.x, at.y);
    // Focus moves right away rather than in the asynchronous `toggle` event: until it
    // does, the terminal still has the keyboard, and xterm swallows the Escape that would
    // close the menu. With no snippets the menu itself takes it.
    (menuEl.querySelector<HTMLElement>('.menu-item') ?? menuEl).focus();
  }

  // Opening is driven by the anchor the terminal supplies; closing is the popover's own.
  $effect(() => {
    if (anchor) void openAt(anchor);
  });

  function choose(snippet: RecipePayload): void {
    if (extractPlaceholders(snippet).length === 0) {
      onInsert(snippet.command);
      onDone();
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
  aria-label={$tr('console.snippets')}
  class="menu max-w-80"
  tabindex="-1"
  ontoggle={(e) => {
    // Dismissed without choosing: hand the keyboard back to the terminal. A choice that
    // opens the parameter dialog keeps it until that dialog is done.
    if ((e as ToggleEvent).newState === 'closed' && !asking) onDone();
  }}
  onkeydown={stepMenu}
>
  <p class="px-3 pb-1 pt-1.5 text-[11px] font-medium uppercase tracking-[0.18em] text-faint">
    {$tr('console.snippets')}
  </p>
  {#if offered.length === 0}
    <p class="px-3 py-2 text-xs text-muted">{$tr('console.noSnippets')}</p>
  {:else}
    {#each offered as snippet (snippet.name)}
      <button
        type="button"
        role="menuitem"
        class="menu-item"
        title={snippet.command}
        onclick={(e) => pick(e, () => choose(snippet))}
      >
        <Icon name="snippets" size={14} />
        <span class="min-w-0 flex-1 truncate">{snippet.name}</span>
      </button>
    {/each}
  {/if}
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
