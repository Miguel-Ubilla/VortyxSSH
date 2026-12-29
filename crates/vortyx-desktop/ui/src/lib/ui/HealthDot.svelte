<script lang="ts">
  // Indicator of server state. Its colour is taken from a semantic token, so the dot
  // tracks the theme and no hue is ever hardcoded.
  import { healthToken, type Health } from '#lib/ui/health.ts';

  let { status, size = 8, label }: { status: Health; size?: number; label?: string } = $props();
</script>

<span
  class="inline-block shrink-0 rounded-full"
  role="img"
  aria-label={label ?? status}
  style="width: {size}px; height: {size}px; background-color: {healthToken(status)};"
></span>
