<script lang="ts">
  // Toggle in the sidebar footer: a single press switches light↔dark. The sun shows while
  // dark (press → light), the moon while light. It is icon-only, so it holds up when collapsed.
  import { colorScheme } from '#lib/features/preferences/scheme.ts';
  import { Button, Icon } from '#lib/ui/index.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';
</script>

<Button
  variant="icon"
  title={$colorScheme === 'dark' ? $tr('nav.switchToLight') : $tr('nav.switchToDark')}
  onclick={() => colorScheme.toggle()}
>
  <Icon name={$colorScheme === 'dark' ? 'sun' : 'moon'} />
</Button>
