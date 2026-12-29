import { writable } from 'svelte/store';
import type { RecipePayload, RecipeOutcome } from '#lib/backend/contract.ts';

// Stored snippets, a mirror of `snippets.toml`. They are reloaded from
// `list_recipes` after each mutation, so the store never diverges from the shared
// source of truth on disk.
export const recipes = writable<RecipePayload[]>([]);

/** The slot of one target host in the results panel of a running snippet. */
export interface RecipeResultRow {
  hostName: string;
  /** Stays true until the `recipe-outcome` of the host arrives. */
  pending: boolean;
  ok: boolean;
  output: string;
}

/** The execution, in flight or just finished, that the results panel renders. */
export interface RecipeRun {
  snippetName: string;
  entries: RecipeResultRow[];
  /** The panel got closed while hosts were still running: the run is retained, hidden, so
   *  quitting still asks about it, and it is discarded when the last host reports. */
  dismissed?: boolean;
}

// The execution currently active, or null if there is none.
export const recipeRun = writable<RecipeRun | null>(null);

// Once no host is pending, a dismissed run has nothing left to display.
function finishRun(run: RecipeRun): RecipeRun | null {
  return run.dismissed && !run.entries.some((e) => e.pending) ? null : run;
}

/** Initialize a run with a pending entry for each target host — invoked right when execute
 *  fires, so each host appears as pending until its result streams back. */
export function startRecipeRun(snippetName: string, hostNames: string[]): void {
  recipeRun.set({
    snippetName,
    entries: hostNames.map((hostName) => ({ hostName, pending: true, ok: false, output: '' }))
  });
}

/** Close the results panel. The core carries on running anything that is still pending. */
export function resetRecipeRun(): void {
  recipeRun.update((run) => (run ? finishRun({ ...run, dismissed: true }) : run));
}

/** Flag every entry of the active run that is still pending as failed. It is used when the
 *  execute command itself rejects, since no per-host results will come and the panel would
 *  otherwise remain stuck on "Running…". */
export function abortPendingRun(errorMessage: string): void {
  recipeRun.update((run) =>
    run
      ? finishRun({
          ...run,
          entries: run.entries.map((e) =>
            e.pending ? { hostName: e.hostName, pending: false, ok: false, output: errorMessage } : e
          )
        })
      : run
  );
}

/** Merge a `recipe-outcome` into the active run, filling the entry of the matching host.
 *  A result for another snippet (name mismatch) or for a host outside the run is
 *  ignored. A late result from an earlier run of the *same* snippet+host may still arrive
 *  (the event has no run id,) — it is harmless, because it reports the same command
 *  again on the same host. Pure, so the router and the tests share a single definition. */
export function foldRunResult(run: RecipeRun | null, payload: RecipeOutcome): RecipeRun | null {
  if (!run || run.snippetName !== payload.snippetName) return run;
  return finishRun({
    ...run,
    entries: run.entries.map((e) =>
      e.hostName === payload.hostName
        ? { hostName: e.hostName, pending: false, ok: payload.ok, output: payload.output }
        : e
    )
  });
}
