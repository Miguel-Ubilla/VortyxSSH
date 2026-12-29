<script lang="ts">
  // Run dialog: gather the values of any declared params, choose one or
  // more hosts to run on (broadcast), then execute. Host references display their live
  // status dot through the shared server-state palette. Semantic tokens exclusively.
  import { get } from 'svelte/store';
  import { SvelteSet } from 'svelte/reactivity';
  import type { RecipePayload } from '#lib/backend/contract.ts';
  import { Button, StatusDot, Icon } from '#lib/ui/index.ts';
  import Modal from '#lib/ui/DialogShell.svelte';
  import { inventory, uniqueByName } from '#lib/features/fleet/inventory.ts';
  import { linkStates } from '#lib/features/fleet/linkStates.ts';
  import { privacyMode, shownHost } from '#lib/shared/privacy.ts';
  import { hostDotStatus } from '#lib/app/commandSearch.ts';
  import { extractPlaceholders } from '#lib/features/recipes/recipeForm.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';

  let {
    snippet,
    onExecute,
    onCancel
  }: {
    snippet: RecipePayload;
    onExecute: (hostNames: string[], params: Record<string, string>) => void;
    onCancel: () => void;
  } = $props();

  // Initialised a single time from `snippet`; the runner is remounted on every open, so the
  // prop cannot change beneath a live instance.
  // svelte-ignore state_referenced_locally
  const params = extractPlaceholders(snippet);
  let values = $state<Record<string, string>>(Object.fromEntries(params.map((p) => [p, ''])));
  // A snippet scoped to a host pre-selects that host — but only when it really is a
  // configured host, so we never seed a target the backend cannot resolve (which would
  // leave the results panel stuck on "Running…"). Broadcast still allows the user to add more.
  // svelte-ignore state_referenced_locally
  const selected = new SvelteSet<string>(
    snippet.scope === 'host' && snippet.host && get(inventory).some((h) => h.name === snippet.host)
      ? [snippet.host]
      : []
  );

  // A single row per name, the first one: the backend runs a name on its first host, so a
  // second row would merely toggle together with it.
  const choices = $derived(uniqueByName($inventory));

  /** On open, focus the first param input to support a keyboard-first run. */
  const focusFirst = (isFirst: boolean) => (node: HTMLInputElement) => {
    if (isFirst) node.focus();
  };

  function togglePick(name: string): void {
    if (selected.has(name)) selected.delete(name);
    else selected.add(name);
  }

  function run(): void {
    if (selected.size === 0) return;
    onExecute([...selected], { ...values });
  }

  const field =
    'w-full rounded-sm bg-surface-inset px-3 py-2 text-sm text-fg outline-hidden ' +
    'focus-visible:ring-2 focus-visible:ring-focus placeholder:text-faint';
</script>

<Modal label={$tr('snippets.run')} onClose={onCancel} wide tall>
  <header class="border-b border-line px-5 py-3.5">
    <h2 class="truncate text-sm font-semibold">{$tr('snippets.runTitle', { name: snippet.name })}</h2>
    <p class="mt-0.5 truncate font-mono text-xs text-faint">{snippet.command}</p>
  </header>

  <!-- The body takes the size of its content and the host list brings its own height limit,
       as the command palette's does. A `flex-1` list inside this dialog collapses to a single
       strip in WebKitGTK, which is what the desktop app renders with. -->
  <div class="min-h-0 space-y-4 overflow-y-auto px-5 py-4">
    {#if params.length}
      <div class="space-y-3">
        <h3 class="text-[11px] font-medium uppercase tracking-[0.18em] text-faint">
          {$tr('snippets.parameters')}
        </h3>
        <!-- Key is the position: params arrive from snippets.toml as they are and the core
             never removes duplicates, so a name key could throw each_key_duplicate. -->
        {#each params as name, i (i)}
          <label class="block space-y-1 text-xs font-medium text-muted">
            <span class="font-mono">{`{{${name}}}`}</span>
            <input {@attach focusFirst(i === 0)} bind:value={values[name]} class={field} placeholder={name} />
          </label>
        {/each}
      </div>
    {/if}

    <div class="space-y-2">
      <h3 class="text-[11px] font-medium uppercase tracking-[0.18em] text-faint">
        {$tr('snippets.runOn', { selected: selected.size, total: choices.length })}
      </h3>
      {#if $inventory.length === 0}
        <p class="text-sm text-muted">{$tr('snippets.noHosts')}</p>
      {:else}
        <ul class="max-h-[min(24rem,50vh)] space-y-1 overflow-y-auto">
          {#each choices as host (host.name)}
            {const checked = $derived(selected.has(host.name))}
            <li>
              <button
                type="button"
                role="checkbox"
                aria-checked={checked}
                aria-label={host.name}
                class="flex w-full items-center gap-3 rounded-sm px-3 py-2 text-left text-sm transition
                  focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus
                  {checked ? 'bg-accent text-accent-fg' : 'text-muted hover:bg-surface-inset hover:text-fg'}"
                onclick={() => togglePick(host.name)}
              >
                <span class="grid h-4 w-4 shrink-0 place-items-center rounded-sm border border-current">
                  {#if checked}<Icon name="check" size={11} />{/if}
                </span>
                <StatusDot status={hostDotStatus($linkStates.get(host.name))} />
                <span class="min-w-0 flex-1 truncate font-medium">{host.name}</span>
                <span class="shrink-0 truncate font-mono text-xs {checked ? '' : 'text-faint'}">
                  {host.user}@{shownHost(host.hostname, $privacyMode)}
                </span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  </div>

  <footer class="flex justify-end gap-2 border-t border-line px-5 py-3">
    <Button variant="ghost" onclick={onCancel}>Cancel</Button>
    <Button variant="primary" onclick={run} disabled={selected.size === 0}>
      Run on {selected.size}
      {selected.size === 1 ? 'host' : 'hosts'}
    </Button>
  </footer>
</Modal>
