// Foundational design primitives shared across the app. Every one of them
// consumes semantic tokens exclusively.
export { default as Button } from '#lib/ui/ActionButton.svelte';
export { default as Chip } from '#lib/ui/Badge.svelte';
export { default as Icon } from '#lib/ui/Glyph.svelte';
export { default as StatusDot } from '#lib/ui/HealthDot.svelte';
export { default as Surface } from '#lib/ui/Panel.svelte';
export { healthToken, type Health } from '#lib/ui/health.ts';
export type { GlyphName } from '#lib/ui/glyphs.ts';
