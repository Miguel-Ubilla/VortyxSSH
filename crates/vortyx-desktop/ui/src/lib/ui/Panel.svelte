<script lang="ts">
  // Panel container — by default it is flat with a hairline border; `raised`
  // applies the one soft elevation that is kept for floating elements.
  import type { Snippet } from 'svelte';

  type Variant = 'default' | 'raised' | 'inset';

  let {
    variant = 'default',
    class: klass = '',
    children
  }: { variant?: Variant; class?: string; children: Snippet } = $props();

  const variants: Record<Variant, string> = {
    default: 'bg-surface border border-line',
    raised: 'bg-surface-raised border border-line shadow-soft',
    inset: 'bg-surface-inset'
  };
</script>

<div class="rounded-sm {variants[variant]} {klass}">
  {@render children()}
</div>
