<script lang="ts">
  // Results of a snippet for each host, driven by the `snippetRun` store:
  // every target host goes pending → ok/failed and shows its output. Colour is carried only by
  // the status dot. It is rendered while a run is active and has not been dismissed.
  import { StatusDot, Button, type Health } from '#lib/ui/index.ts';
  import Modal from '#lib/ui/DialogShell.svelte';
  import { recipeRun, resetRecipeRun, type RecipeResultRow } from '#lib/features/recipes/recipes.ts';
  import { disguiseText } from '#lib/shared/privacy.ts';

  function dot(entry: RecipeResultRow): Health {
    if (entry.pending) return 'unknown';
    return entry.ok ? 'ok' : 'crit';
  }

  function state(entry: RecipeResultRow): string {
    if (entry.pending) return 'running';
    return entry.ok ? 'ok' : 'failed';
  }
</script>

{#if $recipeRun && !$recipeRun.dismissed}
  {@const run = $recipeRun}
  <Modal label="Snippet results" onClose={resetRecipeRun}>
    <header class="border-b border-line px-5 py-3.5">
      <h2 class="truncate text-sm font-semibold">Results — “{run.snippetName}”</h2>
    </header>

    <div class="min-h-0 flex-1 space-y-3 overflow-y-auto px-5 py-4">
      {#each run.entries as entry (entry.hostName)}
        <div class="rounded-sm border border-line">
          <div class="flex items-center gap-2.5 border-b border-line px-3 py-2">
            <StatusDot status={dot(entry)} label="{entry.hostName} {state(entry)}" />
            <span class="min-w-0 flex-1 truncate text-sm font-medium">{entry.hostName}</span>
            <span class="shrink-0 text-[11px] uppercase tracking-wider text-faint">{state(entry)}</span>
          </div>
          {#if entry.pending}
            <p class="px-3 py-2 text-xs text-faint">Running…</p>
          {:else if entry.output.trim()}
            <!-- The output of a failed entry is the backend's error (connect or command), so
                 it is masked; a success is the command's own stdout, displayed unchanged. -->
            <pre
              class="max-h-52 select-text overflow-auto whitespace-pre-wrap break-words px-3 py-2 font-mono text-xs {entry.ok
                ? 'text-muted'
                : 'text-status-crit'}">{entry.ok ? entry.output : $disguiseText(entry.output)}</pre>
          {:else}
            <p class="px-3 py-2 text-xs text-faint">(no output)</p>
          {/if}
        </div>
      {/each}
    </div>

    <footer class="flex justify-end border-t border-line px-5 py-3">
      <Button variant="secondary" onclick={resetRecipeRun}>Close</Button>
    </footer>
  </Modal>
{/if}
