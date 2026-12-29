import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';
import type { RecipeOutcome } from '#lib/backend/contract.ts';
import {
  startRecipeRun,
  resetRecipeRun,
  abortPendingRun,
  foldRunResult,
  recipeRun,
  type RecipeRun
} from '#lib/features/recipes/recipes.ts';

function result(partial: Partial<RecipeOutcome>): RecipeOutcome {
  return { hostName: 'web-1', snippetName: 'deploy', ok: true, output: 'done', ...partial };
}

describe('snippet run lifecycle', () => {
  beforeEach(() => recipeRun.set(null));

  it('beginRun seeds one pending entry per host', () => {
    startRecipeRun('deploy', ['web-1', 'web-2']);
    const run = get(recipeRun);
    expect(run?.snippetName).toBe('deploy');
    expect(run?.entries).toEqual([
      { hostName: 'web-1', pending: true, ok: false, output: '' },
      { hostName: 'web-2', pending: true, ok: false, output: '' }
    ]);
  });

  it('clearRun dismisses a finished run', () => {
    startRecipeRun('deploy', ['web-1']);
    reduceRunResultInto(result({}));
    resetRecipeRun();
    expect(get(recipeRun)).toBeNull();
  });

  it('clearRun keeps a run with hosts pending out of sight until the last one reports', () => {
    startRecipeRun('deploy', ['web-1', 'web-2']);
    reduceRunResultInto(result({ hostName: 'web-1' }));
    resetRecipeRun();
    expect(get(recipeRun)).toMatchObject({ dismissed: true });
    expect(get(recipeRun)?.entries[1].pending).toBe(true);

    reduceRunResultInto(result({ hostName: 'web-2' }));
    expect(get(recipeRun)).toBeNull();
  });

  it('a dismissed run goes once the execute command fails, and a new run starts fresh', () => {
    startRecipeRun('deploy', ['web-1']);
    resetRecipeRun();
    abortPendingRun('boom');
    expect(get(recipeRun)).toBeNull();

    startRecipeRun('deploy', ['web-1']);
    resetRecipeRun();
    startRecipeRun('other', ['web-2']);
    expect(get(recipeRun)?.dismissed).toBeUndefined();
    expect(get(recipeRun)?.snippetName).toBe('other');
  });

  it('failPendingRun fails only the still-pending entries', () => {
    startRecipeRun('deploy', ['web-1', 'web-2']);
    reduceRunResultInto({ hostName: 'web-1', snippetName: 'deploy', ok: true, output: 'done' });
    abortPendingRun('command failed');

    const run = get(recipeRun);
    // web-1 had already resolved — it is left untouched; web-2 was pending — it has now failed.
    expect(run?.entries[0]).toEqual({ hostName: 'web-1', pending: false, ok: true, output: 'done' });
    expect(run?.entries[1]).toEqual({
      hostName: 'web-2',
      pending: false,
      ok: false,
      output: 'command failed'
    });
  });

  it('failPendingRun is a no-op with no active run', () => {
    resetRecipeRun();
    abortPendingRun('boom');
    expect(get(recipeRun)).toBeNull();
  });
});

function reduceRunResultInto(payload: RecipeOutcome): void {
  recipeRun.update((run) => foldRunResult(run, payload));
}

describe('reduceRunResult', () => {
  const base: RecipeRun = {
    snippetName: 'deploy',
    entries: [
      { hostName: 'web-1', pending: true, ok: false, output: '' },
      { hostName: 'web-2', pending: true, ok: false, output: '' }
    ]
  };

  it('fills the matching host entry and clears its pending flag', () => {
    const next = foldRunResult(base, result({ hostName: 'web-1', ok: true, output: 'hi' }));
    expect(next?.entries[0]).toEqual({ hostName: 'web-1', pending: false, ok: true, output: 'hi' });
    // The remaining host is still pending.
    expect(next?.entries[1].pending).toBe(true);
  });

  it('records a failure output', () => {
    const next = foldRunResult(base, result({ hostName: 'web-2', ok: false, output: 'boom' }));
    expect(next?.entries[1]).toEqual({ hostName: 'web-2', pending: false, ok: false, output: 'boom' });
  });

  it('ignores a result for a different snippet (stale run)', () => {
    const next = foldRunResult(base, result({ snippetName: 'other', hostName: 'web-1' }));
    expect(next).toBe(base);
  });

  it('ignores a result for a host not in the run', () => {
    const next = foldRunResult(base, result({ hostName: 'db-9' }));
    expect(next?.entries).toEqual(base.entries);
  });

  it('is a no-op when no run is active', () => {
    expect(foldRunResult(null, result({}))).toBeNull();
  });
});
