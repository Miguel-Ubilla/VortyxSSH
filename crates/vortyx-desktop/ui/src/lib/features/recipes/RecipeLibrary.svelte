<script lang="ts">
  // Snippets selector screen: lists + searches saved snippets, adds/edits/deletes them
  // (round-tripping through `snippets.toml`), and runs them on one or more hosts with
  // per-host results. The CRUD orchestration refreshes the store from disk after every
  // mutation so it never drifts. Colour is reserved for state.
  import { onMount } from 'svelte';
  import { get } from 'svelte/store';
  import type { RecipePayload } from '#lib/backend/contract.ts';
  import { Surface, Chip, Icon, Button } from '#lib/ui/index.ts';
  import { getRecipes, saveRecipe, deleteRecipe, executeRecipe } from '#lib/backend/gateway.ts';
  import { recipes, startRecipeRun, abortPendingRun } from '#lib/features/recipes/recipes.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';
  import { matchRecipes, blankRecipeForm, recipeToForm } from '#lib/features/recipes/recipeForm.ts';
  import SnippetEditor from '#lib/features/recipes/RecipeDialog.svelte';
  import SnippetRunner from '#lib/features/recipes/RecipeLauncher.svelte';
  import SnippetResults from '#lib/features/recipes/RecipeOutput.svelte';
  import Modal from '#lib/ui/DialogShell.svelte';

  type ModalState =
    | { kind: 'add' }
    | { kind: 'edit'; snippet: RecipePayload }
    | { kind: 'run'; snippet: RecipePayload }
    | { kind: 'delete'; snippet: RecipePayload };

  let query = $state('');
  let modal = $state<ModalState | null>(null);
  const visible = $derived(matchRecipes($recipes, query));

  const message = (e: unknown): string => (e instanceof Error ? e.message : String(e));

  async function refresh(): Promise<void> {
    try {
      recipes.set(await getRecipes());
    } catch (e) {
      faultBanner.set(message(e));
    }
  }

  onMount(refresh);

  // Persist an add/edit, then re-read from disk. Throws propagate to the editor so that a
  // failed save shows up inline and keeps the form open.
  async function submit(snippet: RecipePayload, previousName: string | undefined): Promise<void> {
    // `name` is the key of the snippet on disk. Refuse to clobber a *different* snippet that
    // already owns this name; an in-place edit (name unchanged) is fine.
    if (get(recipes).some((s) => s.name === snippet.name && s.name !== previousName)) {
      throw new Error(`A snippet named "${snippet.name}" already exists`);
    }
    // On a rename, save the new entry before dropping the old name: a failure midway then
    // leaves a recoverable duplicate, never a lost snippet.
    await saveRecipe(snippet);
    if (previousName && previousName !== snippet.name) await deleteRecipe(previousName);
    recipes.set(await getRecipes());
    modal = null;
  }

  async function confirmRemoval(name: string): Promise<void> {
    try {
      await deleteRecipe(name);
      recipes.set(await getRecipes());
    } catch (e) {
      faultBanner.set(message(e));
    }
    modal = null;
  }

  async function execute(
    snippet: RecipePayload,
    hostNames: string[],
    params: Record<string, string>
  ): Promise<void> {
    modal = null;
    startRecipeRun(snippet.name, hostNames);
    try {
      await executeRecipe(snippet.name, hostNames, params);
    } catch (e) {
      // The command itself failed (snippet gone, no resolvable hosts): no per-host results will
      // arrive, so fail the entries still pending instead of leaving the panel stuck on
      // "Running…".
      const msg = message(e);
      faultBanner.set(msg);
      abortPendingRun(msg);
    }
  }

  const search =
    'h-9 w-full border border-line bg-surface px-3 text-[13px] text-fg placeholder:text-faint focus-visible:border-line-strong focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-focus';
  const pillClass = 'ctl px-3';
  const iconButtonClass =
    'grid h-8 w-8 place-items-center rounded-sm text-muted transition hover:bg-surface-inset ' +
    'hover:text-fg focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus';
</script>

<section class="flex h-full flex-col px-6 pb-6 pt-3">
  <div class="mb-5 flex items-center gap-3">
    <h1 class="text-lg font-semibold tracking-tight">{$tr('snippets.title')}</h1>
    <div class="ml-auto w-full max-w-xs">
      <input
        bind:value={query}
        class={search}
        placeholder={$tr('snippets.filterPlaceholder')}
        aria-label={$tr('snippets.filterPlaceholder')}
      />
    </div>
    <button type="button" class={pillClass} onclick={() => (modal = { kind: 'add' })}>
      <Icon name="plus" size={14} />
      {$tr('snippets.add')}
    </button>
  </div>

  {#if visible.length === 0}
    <div class="flex flex-1 flex-col items-center justify-center gap-2 text-center">
      {#if $recipes.length === 0}
        <p class="font-medium">{$tr('snippets.emptyTitle')}</p>
        <p class="text-sm text-muted">{$tr('snippets.emptyHint')}</p>
        <button type="button" class="{pillClass} mt-2" onclick={() => (modal = { kind: 'add' })}>
          <Icon name="plus" size={14} />
          {$tr('snippets.add')}
        </button>
      {:else}
        <p class="text-sm text-muted">No snippets match “{query}”.</p>
      {/if}
    </div>
  {:else}
    <!-- Keyed by position: the core never deduplicates snippet names or tags, so a value key
         could throw each_key_duplicate and blank the whole screen. -->
    <ul class="min-h-0 flex-1 space-y-2 overflow-y-auto">
      {#each visible as snippet, i (i)}
        <li>
          <Surface class="flex items-center gap-4 p-4">
            <div class="min-w-0 flex-1">
              <div class="flex flex-wrap items-center gap-2">
                <span class="truncate font-medium" title={snippet.name}>{snippet.name}</span>
                <Chip>{snippet.scope === 'host' && snippet.host ? `host · ${snippet.host}` : 'global'}</Chip>
                {#each snippet.tags ?? [] as tag, t (t)}
                  <Chip variant="outline">{tag}</Chip>
                {/each}
              </div>
              <div class="mt-1 truncate font-mono text-xs text-muted" title={snippet.command}>
                {snippet.command}
              </div>
            </div>
            <div class="flex shrink-0 items-center gap-1.5">
              <button
                type="button"
                class={pillClass}
                title="Run {snippet.name}"
                aria-label="Run {snippet.name}"
                onclick={() => (modal = { kind: 'run', snippet })}
              >
                <Icon name="play" size={12} />
                Run
              </button>
              <button
                type="button"
                class={iconButtonClass}
                title="Edit {snippet.name}"
                aria-label="Edit {snippet.name}"
                onclick={() => (modal = { kind: 'edit', snippet })}
              >
                <Icon name="edit" size={15} />
              </button>
              <button
                type="button"
                class={iconButtonClass}
                title="Delete {snippet.name}"
                aria-label="Delete {snippet.name}"
                onclick={() => (modal = { kind: 'delete', snippet })}
              >
                <Icon name="trash" size={15} />
              </button>
            </div>
          </Surface>
        </li>
      {/each}
    </ul>
  {/if}
</section>

{#if modal?.kind === 'add'}
  <SnippetEditor mode="add" initial={blankRecipeForm()} onSubmit={submit} onCancel={() => (modal = null)} />
{:else if modal?.kind === 'edit'}
  {const snippet = $derived(modal.snippet)}
  <SnippetEditor
    mode="edit"
    initial={recipeToForm(snippet)}
    previousName={snippet.name}
    onSubmit={submit}
    onCancel={() => (modal = null)}
  />
{:else if modal?.kind === 'run'}
  {const snippet = $derived(modal.snippet)}
  <SnippetRunner
    {snippet}
    onExecute={(hostNames, params) => execute(snippet, hostNames, params)}
    onCancel={() => (modal = null)}
  />
{:else if modal?.kind === 'delete'}
  {const snippet = $derived(modal.snippet)}
  <Modal label="Delete snippet" onClose={() => (modal = null)}>
    <div class="space-y-3 px-5 py-4">
      <h2 class="text-sm font-semibold">Delete snippet</h2>
      <p class="text-sm text-muted">
        Delete “{snippet.name}”? This removes it from <span class="font-mono">snippets.toml</span>.
      </p>
      <div class="flex justify-end gap-2 pt-1">
        <Button variant="ghost" onclick={() => (modal = null)}>Cancel</Button>
        <Button variant="primary" onclick={() => confirmRemoval(snippet.name)}>Delete</Button>
      </div>
    </div>
  </Modal>
{/if}

<SnippetResults />
