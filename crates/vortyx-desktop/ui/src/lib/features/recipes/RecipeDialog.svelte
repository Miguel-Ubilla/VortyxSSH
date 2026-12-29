<script lang="ts">
  // Form for adding/editing a snippet. Validation goes through `formToRecipe`;
  // on submit the parent saves and refreshes, and a rejected save is shown
  // inline without closing the dialog. Semantic tokens exclusively.
  import { onMount } from 'svelte';
  import type { RecipePayload } from '#lib/backend/contract.ts';
  import { Button } from '#lib/ui/index.ts';
  import Modal from '#lib/ui/DialogShell.svelte';
  import Select from '#lib/ui/Picker.svelte';
  import { formToRecipe, type RecipeFormState } from '#lib/features/recipes/recipeForm.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';

  let {
    mode,
    initial,
    previousName,
    onSubmit,
    onCancel
  }: {
    mode: 'add' | 'edit';
    initial: RecipeFormState;
    previousName?: string;
    onSubmit: (snippet: RecipePayload, previousName: string | undefined) => Promise<void>;
    onCancel: () => void;
  } = $props();

  // Initialised a single time from `initial`; the editor is remounted on every open, so the
  // prop cannot change beneath a live instance.
  // svelte-ignore state_referenced_locally
  let fields = $state<RecipeFormState>({ ...initial });
  let error = $state<string | null>(null);
  let submitting = $state(false);
  let nameField = $state<HTMLInputElement>();

  onMount(() => nameField?.focus());

  async function save(): Promise<void> {
    const result = formToRecipe(fields);
    if (!result.ok) {
      error = result.error;
      return;
    }
    error = null;
    submitting = true;
    try {
      await onSubmit(result.snippet, previousName);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      submitting = false;
    }
  }

  const label = 'block space-y-1 text-xs font-medium text-muted';
  const field =
    'w-full rounded-sm bg-surface-inset px-3 py-2 text-sm text-fg outline-hidden ' +
    'focus-visible:ring-2 focus-visible:ring-focus placeholder:text-faint';
</script>

<Modal label={mode === 'add' ? $tr('snippets.add') : $tr('snippets.editTitle')} onClose={onCancel}>
  <form
    onsubmit={(e) => {
      e.preventDefault();
      void save();
    }}
    class="flex min-h-0 flex-col"
  >
    <header class="border-b border-line px-5 py-3.5">
      <h2 class="text-sm font-semibold">
        {mode === 'add' ? $tr('snippets.add') : $tr('snippets.editTitle')}
      </h2>
    </header>

    <div class="min-h-0 flex-1 space-y-3.5 overflow-y-auto px-5 py-4">
      <label class={label}>
        <span>{$tr('snippets.name')}</span>
        <input bind:this={nameField} bind:value={fields.name} class={field} placeholder="restart-service" />
      </label>

      <label class={label}>
        <span>{$tr('snippets.command')}</span>
        <textarea
          bind:value={fields.command}
          rows="3"
          class="{field} resize-y font-mono"
          placeholder="systemctl restart {'{{service}}'}"></textarea>
      </label>

      <div class="grid grid-cols-2 gap-3">
        <label class={label}>
          <span>{$tr('snippets.scope')}</span>
          <Select bind:value={fields.scope} class={field}>
            <option value="global">global</option>
            <option value="host">host</option>
          </Select>
        </label>
        <label class={label}>
          <span>
            {$tr('snippets.host')}
            {fields.scope === 'host' ? $tr('snippets.required') : $tr('snippets.optional')}
          </span>
          <input bind:value={fields.host} class={field} placeholder="web-1" />
        </label>
      </div>

      <label class={label}>
        <span>{$tr('snippets.tags')}</span>
        <input bind:value={fields.tags} class={field} placeholder="ops, deploy" />
      </label>

      <div class="space-y-1">
        <label class={label}>
          <span>{$tr('snippets.params')}</span>
          <input bind:value={fields.params} class={field} placeholder="service, timeout" />
        </label>
        <p class="text-[11px] text-faint">
          {$tr('snippets.paramsHint')}
        </p>
      </div>

      {#if error}
        <p class="text-xs text-status-crit">{error}</p>
      {/if}
    </div>

    <footer class="flex justify-end gap-2 border-t border-line px-5 py-3">
      <Button variant="ghost" onclick={onCancel}>Cancel</Button>
      <Button variant="primary" type="submit" disabled={submitting}>
        {mode === 'add' ? 'Add snippet' : 'Save'}
      </Button>
    </footer>
  </form>
</Modal>
