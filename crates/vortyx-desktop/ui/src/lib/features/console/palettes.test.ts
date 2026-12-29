import { describe, expect, it } from 'vitest';
import { toXtermTheme } from '#lib/features/console/palettes.ts';

// The xterm theme comes from the tokens and is applied to each live terminal when
// toggled. Light and dark have to differ on the surfaces that a toggle re-paints, and each
// must define the complete colour set xterm renders from — else a toggle would leave
// a terminal only partly themed.
const ANSI = [
  'black',
  'red',
  'green',
  'yellow',
  'blue',
  'magenta',
  'cyan',
  'white',
  'brightBlack',
  'brightRed',
  'brightGreen',
  'brightYellow',
  'brightBlue',
  'brightMagenta',
  'brightCyan',
  'brightWhite'
] as const;

describe('xtermTheme', () => {
  it('light and dark differ on the load-bearing surfaces', () => {
    const light = toXtermTheme('light');
    const dark = toXtermTheme('dark');
    expect(dark.background).not.toBe(light.background);
    expect(dark.foreground).not.toBe(light.foreground);
    expect(dark.cursor).not.toBe(light.cursor);
  });

  it('both themes define background, foreground, cursor and all 16 ANSI colours', () => {
    for (const theme of [toXtermTheme('light'), toXtermTheme('dark')]) {
      expect(theme.background).toBeTruthy();
      expect(theme.foreground).toBeTruthy();
      expect(theme.cursor).toBeTruthy();
      for (const name of ANSI) expect(theme[name], `missing ${name}`).toBeTruthy();
    }
  });
});
