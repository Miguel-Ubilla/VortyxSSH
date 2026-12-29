<script lang="ts">
  // Icon mark of Vortyx SSH, drawn from the app's static asset.
  let { size = 20, title = 'Vortyx SSH' }: { size?: number; title?: string } = $props();
</script>

<img
  src="/brand-mark.png"
  alt={title}
  width={size}
  height={size}
  class="shrink-0 object-contain"
  draggable="false"
/>
