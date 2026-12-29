import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

// Glyphs of Nerd Font sit in the Private Use Area, and no system monospace family
// includes it. Raw remote output is rendered by two surfaces — xterm (with its own
// `fontFamily`) and the chrome's `font-mono` utility, which snippet results and SFTP
// previews use — and their stacks are declared in separate files, so they drift apart silently.
const UI = new URL('../../../../', import.meta.url);

const NERD_FAMILIES = [
  'Symbols Nerd Font Mono',
  'Symbols Nerd Font',
  'MesloLGS NF',
  'JetBrainsMono Nerd Font Mono',
  'JetBrainsMono Nerd Font',
  'Hack Nerd Font Mono',
  'Hack Nerd Font',
  'FiraCode Nerd Font Mono',
  'FiraCode Nerd Font'
];

const STACKS: [string, string][] = [
  ['the terminal stack', 'src/lib/features/console/ConsoleView.svelte'],
  ['the chrome font-mono stack', 'src/app.css']
];

const read = (relative: string): string => readFileSync(fileURLToPath(new URL(relative, UI)), 'utf8');

// Prose mentions these families as well, and an index measured over a comment says
// nothing about the declaration — so comments are removed before any measuring. The cut
// runs from `//` to the end of the line instead of dropping the whole line, and it never
// happens inside a `://` scheme.
const declarations = (relative: string): string =>
  read(relative)
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/(?<!:)\/\/[^\n]*/g, '');

// `ui-monospace` ends in "monospace" too, so the generic must be matched separately.
const GENERIC = /(?<![-\w])monospace/;

// The closing quote fixes the full family name: lacking it, `Symbols Nerd Font` is
// matched by the `Symbols Nerd Font Mono` entry, and removing it would go unnoticed.
const entry = (family: string): RegExp => new RegExp(`${family}["']`);

describe('Nerd Font fallback', () => {
  for (const [label, file] of STACKS) {
    it(`${label} names every fallback family`, () => {
      const source = declarations(file);
      for (const family of NERD_FAMILIES) {
        expect(source, `${file} no longer falls back to ${family}`).toMatch(entry(family));
      }
    });

    it(`${label} keeps every patched family behind the generic monospace`, () => {
      // This rule carries the weight, and it differs from "behind the named system families":
      // those named ones exist only on macOS/Windows, so on Linux whatever precedes the
      // generic turns into the Latin face and sizes the terminal cell on its own.
      const source = declarations(file);
      const generic = source.search(GENERIC);
      expect(generic, `${file} no longer names the generic monospace family`).toBeGreaterThan(-1);
      for (const family of NERD_FAMILIES) {
        expect(source.search(entry(family)), `${file} puts ${family} ahead of the generic`).toBeGreaterThan(
          generic
        );
      }
    });
  }
});
