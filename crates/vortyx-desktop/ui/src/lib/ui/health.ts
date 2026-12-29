// The only chromatic layer in the design is the colour that signals server state.
// Every state maps to a semantic token, so it follows theme changes along with
// everything else; `unknown` (not probed yet / connecting) remains neutral instead
// of getting a colour made up for it.
export type Health = 'ok' | 'warn' | 'crit' | 'off' | 'unknown';

const HEALTH_TOKEN: Record<Health, string> = {
  ok: 'var(--status-ok)',
  warn: 'var(--status-warn)',
  crit: 'var(--status-crit)',
  off: 'var(--status-off)',
  unknown: 'var(--text-faint)'
};

export function healthToken(status: Health): string {
  return HEALTH_TOKEN[status];
}
