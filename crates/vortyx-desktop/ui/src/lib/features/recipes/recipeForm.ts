// Pure logic for the snippet form + list, with no Svelte components involved
// so it can be unit-tested; `RecipeLibrary.svelte`/`RecipeDialog.svelte` render it. The
// validation holds the `snippets.toml` shape in a single place.

import type { RecipePayload, RecipeScopePayload } from '#lib/backend/contract.ts';

/** Form fields that can be edited (tags/params are raw comma-separated text). */
export interface RecipeFormState {
  name: string;
  command: string;
  scope: RecipeScopePayload;
  host: string;
  tags: string;
  params: string;
}

export function blankRecipeForm(): RecipeFormState {
  return { name: '', command: '', scope: 'global', host: '', tags: '', params: '' };
}

export function recipeToForm(s: RecipePayload): RecipeFormState {
  return {
    name: s.name,
    command: s.command,
    scope: s.scope,
    host: s.host ?? '',
    tags: (s.tags ?? []).join(', '),
    params: (s.params ?? []).join(', ')
  };
}

function splitTags(raw: string): string[] {
  return raw
    .split(',')
    .map((t) => t.trim())
    .filter(Boolean);
}

export type RecipeFormOutcome = { ok: true; snippet: RecipePayload } | { ok: false; error: string };

/** Validates and builds a `RecipePayload`, or returns an error message. Rules: name and command are
 *  mandatory; host is mandatory when scope is 'host' but kept if supplied under 'global';
 *  tags/params are split, trimmed, and turned into `undefined` when empty (so the wire form
 *  stays sparse,). */
export function formToRecipe(f: RecipeFormState): RecipeFormOutcome {
  const name = f.name.trim();
  if (!name) return { ok: false, error: 'Name cannot be empty' };
  const command = f.command.trim();
  if (!command) return { ok: false, error: 'Command cannot be empty' };
  const scope: RecipeScopePayload = f.scope === 'host' ? 'host' : 'global';
  const host = f.host.trim();
  if (scope === 'host' && !host) {
    return { ok: false, error: "Host is required when scope is 'host'" };
  }
  const tags = splitTags(f.tags);
  const params = splitTags(f.params);
  return {
    ok: true,
    snippet: {
      name,
      command,
      scope,
      host: host || undefined,
      tags: tags.length ? tags : undefined,
      params: params.length ? params : undefined
    }
  };
}

/** Names of the parameters a snippet declares (they drive the prompts of the run dialog). */
export function extractPlaceholders(s: RecipePayload): string[] {
  return s.params ?? [];
}

/** Filter by case-insensitive substring across name / command / tags. An empty query keeps all items; order is preserved. */
export function matchRecipes(list: RecipePayload[], query: string): RecipePayload[] {
  const q = query.trim().toLowerCase();
  if (!q) return list;
  return list.filter(
    (s) =>
      s.name.toLowerCase().includes(q) ||
      s.command.toLowerCase().includes(q) ||
      (s.tags ?? []).some((t) => t.toLowerCase().includes(q))
  );
}

/** The snippets that apply to a terminal on `hostName`: every global one, plus those scoped to
 *  that very host. A snippet scoped to another host is never offered. Order is preserved. */
export function recipesForHost(list: RecipePayload[], hostName: string): RecipePayload[] {
  return list.filter((s) => s.scope === 'global' || (s.scope === 'host' && s.host === hostName));
}

const PLACEHOLDER = /\{\{([\s\S]*?)\}\}/g;

/** Substitutes `{{name}}` in `command`, mirroring the backend's `fill_placeholders` so that a
 *  snippet pasted into a terminal reads exactly as it would when run on hosts: only declared
 *  names that were given a value are replaced, every other token stays as written, and a
 *  value is never scanned again (so it cannot smuggle in a further placeholder). */
export function fillPlaceholders(
  command: string,
  declared: readonly string[] | null | undefined,
  values: Record<string, string>
): string {
  if (!declared) return command;
  const known = new Set(declared);
  return command.replace(PLACEHOLDER, (token, name: string) =>
    known.has(name) && Object.hasOwn(values, name) ? values[name] : token
  );
}
