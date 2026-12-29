<script lang="ts">
  // A `<select>` whose platform control chrome has been removed. If left native, WebKit
  // draws the popup button of macOS itself — a light grey gradient with a double
  // arrow — and disregards every colour utility applied to it, so the field showed up
  // on the dark form as a bright hole unlike any of the neighbouring inputs. GTK and
  // Windows render their own variants of that same problem. The chevron below is
  // ours, which makes the closed control look the same on every OS; the open list
  // remains the platform's, and that is the point of using a real `<select>`
  // (keyboard, screen readers and touch all keep working).
  import type { Snippet } from 'svelte';
  import type { HTMLSelectAttributes } from 'svelte/elements';

  let {
    value = $bindable(),
    class: className = '',
    children,
    ...rest
  }: { value: string; class?: string; children: Snippet } & Omit<
    HTMLSelectAttributes,
    'value' | 'class' | 'children'
  > = $props();
</script>

<span class="relative block">
  <!-- `pr-9` keeps the chevron from overlapping the longest option. -->
  <select bind:value {...rest} class="{className} appearance-none pr-9">
    {@render children()}
  </select>
  <svg
    class="pointer-events-none absolute right-3 top-1/2 h-3 w-3 -translate-y-1/2 text-faint"
    viewBox="0 0 12 12"
    fill="none"
    stroke="currentColor"
    stroke-width="1.5"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
  >
    <path d="M3 4.5 6 7.5 9 4.5" />
  </svg>
</span>
