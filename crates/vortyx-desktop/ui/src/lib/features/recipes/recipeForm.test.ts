import { describe, expect, it } from 'vitest';
import type { RecipePayload } from '#lib/backend/contract.ts';
import {
  extractPlaceholders,
  recipesForHost,
  fillPlaceholders,
  blankRecipeForm,
  matchRecipes,
  recipeToForm,
  formToRecipe,
  type RecipeFormState
} from '#lib/features/recipes/recipeForm.ts';

function fields(partial: Partial<RecipeFormState>): RecipeFormState {
  return { ...blankRecipeForm(), ...partial };
}

function snippet(partial: Partial<RecipePayload>): RecipePayload {
  return { name: 'n', command: 'ls', scope: 'global', ...partial };
}

describe('formToRecipe', () => {
  it('rejects an empty name', () => {
    const r = formToRecipe(fields({ name: '  ', command: 'ls' }));
    expect(r).toEqual({ ok: false, error: 'Name cannot be empty' });
  });

  it('rejects an empty command', () => {
    const r = formToRecipe(fields({ name: 'n', command: '   ' }));
    expect(r).toEqual({ ok: false, error: 'Command cannot be empty' });
  });

  it('requires a host when scope is host', () => {
    const r = formToRecipe(fields({ name: 'n', command: 'ls', scope: 'host', host: '' }));
    expect(r).toEqual({ ok: false, error: "Host is required when scope is 'host'" });
  });

  it('keeps a host provided under global scope', () => {
    const r = formToRecipe(fields({ name: 'n', command: 'ls', scope: 'global', host: 'web' }));
    expect(r.ok && r.snippet.host).toBe('web');
  });

  it('trims and splits tags and params, dropping blanks', () => {
    const r = formToRecipe(fields({ name: 'n', command: 'ls', tags: 'a, b ,,', params: 'p1, p2' }));
    expect(r.ok && r.snippet.tags).toEqual(['a', 'b']);
    expect(r.ok && r.snippet.params).toEqual(['p1', 'p2']);
  });

  it('drops empty tags/params to undefined so the wire form stays sparse', () => {
    const r = formToRecipe(fields({ name: 'n', command: 'ls', tags: ' , ', params: '' }));
    expect(r.ok && r.snippet.tags).toBeUndefined();
    expect(r.ok && r.snippet.params).toBeUndefined();
  });

  it('trims the name and command', () => {
    const r = formToRecipe(fields({ name: '  deploy ', command: '  ls -la  ' }));
    expect(r.ok && r.snippet.name).toBe('deploy');
    expect(r.ok && r.snippet.command).toBe('ls -la');
  });
});

describe('formFromSnippet round-trips through formToSnippet', () => {
  it('reconstructs the same snippet from its form fields', () => {
    const original = snippet({
      name: 'restart',
      command: 'systemctl restart {{svc}}',
      scope: 'host',
      host: 'web-1',
      tags: ['ops', 'deploy'],
      params: ['svc']
    });
    const r = formToRecipe(recipeToForm(original));
    expect(r).toEqual({ ok: true, snippet: original });
  });
});

describe('declaredParams', () => {
  it('returns the declared params or an empty list', () => {
    expect(extractPlaceholders(snippet({ params: ['a', 'b'] }))).toEqual(['a', 'b']);
    expect(extractPlaceholders(snippet({ params: undefined }))).toEqual([]);
  });
});

describe('matchRecipes', () => {
  const list: RecipePayload[] = [
    snippet({ name: 'deploy', command: 'git pull', tags: ['ops'] }),
    snippet({ name: 'backup', command: 'pg_dump db', tags: ['db'] }),
    snippet({ name: 'restart', command: 'systemctl restart nginx' })
  ];

  it('returns everything for an empty query, order preserved', () => {
    expect(matchRecipes(list, '').map((s) => s.name)).toEqual(['deploy', 'backup', 'restart']);
  });

  it('matches on name', () => {
    expect(matchRecipes(list, 'depl').map((s) => s.name)).toEqual(['deploy']);
  });

  it('matches on command', () => {
    expect(matchRecipes(list, 'systemctl').map((s) => s.name)).toEqual(['restart']);
  });

  it('matches on a tag', () => {
    expect(matchRecipes(list, 'db').map((s) => s.name)).toEqual(['backup']);
  });

  it('is case-insensitive', () => {
    expect(matchRecipes(list, 'DEPLOY').map((s) => s.name)).toEqual(['deploy']);
  });

  it('returns nothing when there is no match', () => {
    expect(matchRecipes(list, 'zzz')).toEqual([]);
  });
});

describe('recipesForHost', () => {
  const make = (name: string, scope: RecipePayload['scope'], host?: string): RecipePayload => ({
    name,
    command: name,
    scope,
    host
  });
  const list = [
    make('everywhere', 'global'),
    make('only-web', 'host', 'web-1'),
    make('only-db', 'host', 'db-1'),
    make('global-with-host', 'global', 'db-1')
  ];

  it('offers the global snippets and those of this host, in order', () => {
    expect(recipesForHost(list, 'web-1').map((s) => s.name)).toEqual([
      'everywhere',
      'only-web',
      'global-with-host'
    ]);
  });

  it('never offers a snippet scoped to another host', () => {
    expect(recipesForHost(list, 'web-1').some((s) => s.name === 'only-db')).toBe(false);
    expect(recipesForHost(list, 'nobody').map((s) => s.name)).toEqual(['everywhere', 'global-with-host']);
  });

  it('gives nothing for an empty list', () => {
    expect(recipesForHost([], 'web-1')).toEqual([]);
  });
});

describe('fillPlaceholders', () => {
  it('replaces every occurrence of a declared name', () => {
    expect(fillPlaceholders('cp {{f}} {{f}}.bak', ['f'], { f: 'a.txt' })).toBe('cp a.txt a.txt.bak');
  });

  it('leaves a command untouched when nothing is declared', () => {
    expect(fillPlaceholders('echo {{x}}', undefined, { x: '1' })).toBe('echo {{x}}');
    expect(fillPlaceholders('echo {{x}}', null, { x: '1' })).toBe('echo {{x}}');
  });

  it('keeps an undeclared token, and a declared one with no value, as written', () => {
    expect(fillPlaceholders('{{a}} {{b}} {{c}}', ['a', 'b'], { a: '1' })).toBe('1 {{b}} {{c}}');
  });

  it('substitutes an empty value', () => {
    expect(fillPlaceholders('x{{a}}y', ['a'], { a: '' })).toBe('xy');
  });

  it('is single-pass: a value holding a placeholder is not expanded again', () => {
    expect(fillPlaceholders('{{a}} {{b}}', ['a', 'b'], { a: '{{b}}', b: 'B' })).toBe('{{b}} B');
  });

  it('emits an unterminated token verbatim', () => {
    expect(fillPlaceholders('echo {{a} and {{a', ['a'], { a: '1' })).toBe('echo {{a} and {{a');
  });

  it('does not read inherited properties as values', () => {
    expect(fillPlaceholders('{{toString}}', ['toString'], {})).toBe('{{toString}}');
  });
});
