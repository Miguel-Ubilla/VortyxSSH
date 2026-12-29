import { derived, readable, writable } from 'svelte/store';
import { lang } from '#lib/shared/lang/lang.ts';

// The moment the fleet last reported in: the status strip shows "checked 3 min ago". Any
// host sample or link-state change counts, because either one shows the pollers are alive.
export const lastChecked = writable<number | null>(null);

export const markChecked = (at = Date.now()): void => lastChecked.set(at);

// A low-resolution clock, so the label gets older without each sample re-rendering the strip.
const clock = readable(Date.now(), (set) => {
  const timer = setInterval(() => set(Date.now()), 15_000);
  return () => clearInterval(timer);
});

/** "just now", "3 min ago", "2 h ago" — written in the active language. */
export function relativeAge(then: number, now: number, locale: string): string {
  const seconds = Math.max(0, Math.round((now - then) / 1000));
  const units: [Intl.RelativeTimeFormatUnit, number][] = [
    ['day', 86_400],
    ['hour', 3_600],
    ['minute', 60]
  ];
  const formatter = new Intl.RelativeTimeFormat(locale, { numeric: 'auto', style: 'short' });
  for (const [unit, size] of units) {
    if (seconds >= size) return formatter.format(-Math.floor(seconds / size), unit);
  }
  return formatter.format(0, 'second');
}

export const ago = derived(
  [clock, lang],
  ([$now, $locale]) =>
    (then: number): string =>
      relativeAge(then, $now, $locale)
);
