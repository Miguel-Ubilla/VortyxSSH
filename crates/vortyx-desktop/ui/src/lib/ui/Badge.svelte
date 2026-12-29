<script lang="ts">
  // pill/tag. Uses semantic tokens exclusively.
  import type { Snippet } from 'svelte';

  type Variant = 'default' | 'solid' | 'outline';

  let { variant = 'default', children }: { variant?: Variant; children: Snippet } = $props();

  const variants: Record<Variant, string> = {
    default: 'bg-surface-inset text-fg',
    solid: 'bg-accent text-accent-fg',
    outline: 'border border-line text-muted'
  };
</script>

<span class="inline-flex items-center rounded-sm px-3 py-1 text-xs font-medium {variants[variant]}">
  {@render children()}
</span>
