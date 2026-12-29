import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

// A plain `<select>` gets drawn by the platform instead of the theme: WebKit paints the
// popup button of macOS over any colour utility applied to it, so one placed directly in a form
// turns into a bright native control amid the app's own fields. The remedy is structural —
// send every select through `Picker.svelte`, which removes that chrome — so protect it
// structurally as well, just as the colour-token rule is protected.
const SRC = fileURLToPath(new URL('../..', import.meta.url));
const COMPONENT = 'lib/ui/Picker.svelte';

function svelteFiles(): string[] {
  return readdirSync(SRC, { recursive: true, encoding: 'utf8' })
    .filter((f) => f.endsWith('.svelte'))
    .map((f) => join(SRC, f));
}

describe('select controls', () => {
  it('only Picker.svelte renders a raw <select>', () => {
    const files = svelteFiles();
    expect(files.length).toBeGreaterThan(0);

    const offenders = files.filter(
      (file) => !file.endsWith(COMPONENT) && readFileSync(file, 'utf8').includes('<select')
    );
    expect(offenders).toEqual([]);
  });

  it('Picker.svelte strips the native control chrome', () => {
    const source = readFileSync(join(SRC, COMPONENT), 'utf8');

    // If this is missing, the platform draws its own control and all colour utilities on the
    // element get ignored.
    expect(source).toMatch(/<select[^>]*appearance-none/s);
    // The chevron stands in for the native one, so it must stay outside the hit area and
    // get its colour from the theme instead of a literal.
    expect(source).toContain('pointer-events-none');
    expect(source).toContain('stroke="currentColor"');
  });
});
