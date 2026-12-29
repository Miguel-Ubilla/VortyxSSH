import type { ITheme } from '@xterm/xterm';
import type { ColorScheme } from '#lib/features/preferences/scheme.ts';
import type { ConsolePaletteId } from '#lib/features/console/consolePalette.ts';

const paletteDark: ITheme = {
  background: '#212121',
  foreground: '#e4e7ec',
  cursor: '#ffffff',
  cursorAccent: '#212121',
  selectionBackground: 'rgba(255, 255, 255, 0.18)',
  black: '#3a3f45',
  red: '#f07777',
  green: '#5fd08a',
  yellow: '#e8c15a',
  blue: '#7aa2f7',
  magenta: '#bb9af7',
  cyan: '#7dcfff',
  white: '#c8ccd4',
  brightBlack: '#5b6066',
  brightRed: '#ff8f8f',
  brightGreen: '#7fe0a3',
  brightYellow: '#f0d178',
  brightBlue: '#9ab8ff',
  brightMagenta: '#d0b8ff',
  brightCyan: '#9ee0ff',
  brightWhite: '#ffffff'
};

const paletteLight: ITheme = {
  background: '#ffffff',
  foreground: '#212121',
  cursor: '#212121',
  cursorAccent: '#ffffff',
  selectionBackground: 'rgba(33, 33, 33, 0.15)',
  black: '#212121',
  red: '#c0392b',
  green: '#1e824c',
  yellow: '#b7791f',
  blue: '#2f6feb',
  magenta: '#8250df',
  cyan: '#1b7c83',
  white: '#aeb7c2',
  brightBlack: '#5b6066',
  brightRed: '#d64545',
  brightGreen: '#2a9d5c',
  brightYellow: '#c88a2a',
  brightBlue: '#4785ff',
  brightMagenta: '#9a5cf0',
  brightCyan: '#2596a0',
  brightWhite: '#212121'
};

const paletteGreenTerm: ITheme = {
  background: '#141726',
  foreground: '#26d06b',
  cursor: '#26d06b',
  cursorAccent: '#141726',
  selectionBackground: 'rgba(38, 208, 107, 0.22)',
  black: '#1e2238',
  red: '#ff5572',
  green: '#26d06b',
  yellow: '#f6c85f',
  blue: '#4aa8ff',
  magenta: '#d4359e',
  cyan: '#38d9c0',
  white: '#c9d1d9',
  brightBlack: '#566080',
  brightRed: '#ff7088',
  brightGreen: '#4be889',
  brightYellow: '#ffe07d',
  brightBlue: '#70bcff',
  brightMagenta: '#ef52ba',
  brightCyan: '#5ef0d8',
  brightWhite: '#ffffff'
};

const draculaScheme: ITheme = {
  background: '#282a36',
  foreground: '#f8f8f2',
  cursor: '#ff79c6',
  cursorAccent: '#282a36',
  selectionBackground: 'rgba(68, 71, 90, 0.7)',
  black: '#21222c',
  red: '#ff5555',
  green: '#50fa7b',
  yellow: '#f1fa8c',
  blue: '#bd93f9',
  magenta: '#ff79c6',
  cyan: '#8be9fd',
  white: '#f8f8f2',
  brightBlack: '#6272a4',
  brightRed: '#ff6e6e',
  brightGreen: '#69ff94',
  brightYellow: '#ffffa5',
  brightBlue: '#d6acff',
  brightMagenta: '#ff92df',
  brightCyan: '#a4ffff',
  brightWhite: '#ffffff'
};

const tokyoNightScheme: ITheme = {
  background: '#1a1b26',
  foreground: '#a9b1d6',
  cursor: '#7aa2f7',
  cursorAccent: '#1a1b26',
  selectionBackground: 'rgba(122, 162, 247, 0.25)',
  black: '#15161e',
  red: '#f7768e',
  green: '#9ece6a',
  yellow: '#e0af68',
  blue: '#7aa2f7',
  magenta: '#bb9af7',
  cyan: '#7dcfff',
  white: '#a9b1d6',
  brightBlack: '#414868',
  brightRed: '#ff899d',
  brightGreen: '#b9f27c',
  brightYellow: '#ff9e64',
  brightBlue: '#8db0ff',
  brightMagenta: '#c7a9ff',
  brightCyan: '#b4f9f8',
  brightWhite: '#c0caf5'
};

const nordScheme: ITheme = {
  background: '#2e3440',
  foreground: '#d8dee9',
  cursor: '#88c0d0',
  cursorAccent: '#2e3440',
  selectionBackground: 'rgba(136, 192, 208, 0.22)',
  black: '#3b4252',
  red: '#bf616a',
  green: '#a3be8c',
  yellow: '#ebcb8b',
  blue: '#81a1c1',
  magenta: '#b48ead',
  cyan: '#88c0d0',
  white: '#e5e9f0',
  brightBlack: '#4c566a',
  brightRed: '#d06f79',
  brightGreen: '#b1d196',
  brightYellow: '#f0d399',
  brightBlue: '#8cafd2',
  brightMagenta: '#c89ec0',
  brightCyan: '#93ccdc',
  brightWhite: '#eceff4'
};

const gruvboxScheme: ITheme = {
  background: '#282828',
  foreground: '#ebdbb2',
  cursor: '#fabd2f',
  cursorAccent: '#282828',
  selectionBackground: 'rgba(250, 189, 47, 0.22)',
  black: '#282828',
  red: '#cc241d',
  green: '#98971a',
  yellow: '#d79921',
  blue: '#458588',
  magenta: '#b16286',
  cyan: '#689d6a',
  white: '#a89984',
  brightBlack: '#928374',
  brightRed: '#fb4934',
  brightGreen: '#b8bb26',
  brightYellow: '#fabd2f',
  brightBlue: '#83a598',
  brightMagenta: '#d3869b',
  brightCyan: '#8ec07c',
  brightWhite: '#ebdbb2'
};

const matrixScheme: ITheme = {
  background: '#0a0f0d',
  foreground: '#00e676',
  cursor: '#00ff88',
  cursorAccent: '#0a0f0d',
  selectionBackground: 'rgba(0, 230, 118, 0.22)',
  black: '#0f1914',
  red: '#ff5252',
  green: '#00e676',
  yellow: '#b9f6ca',
  blue: '#00b0ff',
  magenta: '#69f0ae',
  cyan: '#1de9b6',
  white: '#a5d6a7',
  brightBlack: '#33691e',
  brightRed: '#ff8a80',
  brightGreen: '#69f0ae',
  brightYellow: '#ccff90',
  brightBlue: '#40c4ff',
  brightMagenta: '#b9f6ca',
  brightCyan: '#64ffda',
  brightWhite: '#e8f5e9'
};

export interface PaletteOption {
  id: ConsolePaletteId;
  name: string;
  bg: string;
  fg: string;
  accent: string;
}

export const PALETTE_CATALOG: PaletteOption[] = [
  { id: 'auto', name: 'Auto', bg: '#212121', fg: '#e4e7ec', accent: '#7aa2f7' },
  { id: 'termius-green', name: 'Termius Green', bg: '#141726', fg: '#26d06b', accent: '#d4359e' },
  { id: 'dracula', name: 'Dracula', bg: '#282a36', fg: '#f8f8f2', accent: '#ff79c6' },
  { id: 'tokyo-night', name: 'Tokyo Night', bg: '#1a1b26', fg: '#a9b1d6', accent: '#7aa2f7' },
  { id: 'nord', name: 'Nord', bg: '#2e3440', fg: '#d8dee9', accent: '#88c0d0' },
  { id: 'gruvbox', name: 'Gruvbox', bg: '#282828', fg: '#ebdbb2', accent: '#fabd2f' },
  { id: 'matrix', name: 'Matrix', bg: '#0a0f0d', fg: '#00e676', accent: '#00ff88' }
];

const PALETTE_PRESETS: Record<Exclude<ConsolePaletteId, 'auto'>, ITheme> = {
  'termius-green': paletteGreenTerm,
  dracula: draculaScheme,
  'tokyo-night': tokyoNightScheme,
  nord: nordScheme,
  gruvbox: gruvboxScheme,
  matrix: matrixScheme
};

/** Gives the xterm theme object matching the app theme + the chosen terminal theme. */
export function toXtermTheme(appTheme: ColorScheme, termTheme: ConsolePaletteId = 'auto'): ITheme {
  if (termTheme === 'auto') {
    return appTheme === 'light' ? paletteLight : paletteDark;
  }
  return PALETTE_PRESETS[termTheme] ?? paletteDark;
}
