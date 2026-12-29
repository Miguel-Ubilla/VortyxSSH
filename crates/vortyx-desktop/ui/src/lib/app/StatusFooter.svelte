<script lang="ts">
  // Bottom strip: how the fleet looks at this moment, when it was last checked, and where
  // background errors show up. Colour lives only in the status dots.
  import { faultBanner } from '#lib/app/faults.ts';
  import { fleetSummary } from '#lib/features/fleet/fleetSummary.ts';
  import { lastChecked, ago } from '#lib/features/fleet/freshness.ts';
  import { disguiseText, privacyMode } from '#lib/shared/privacy.ts';
  import { privacyChordLabel } from '#lib/app/chords.ts';
  import { Icon, StatusDot } from '#lib/ui/index.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';
</script>

<footer
  class="flex h-8 shrink-0 items-center justify-between gap-4 border-t border-line bg-surface px-4 text-[11px] font-semibold tracking-[0.08em] text-muted uppercase"
>
  {#if $faultBanner}
    {@const text = $disguiseText($faultBanner)}
    <!-- A long error (a hint to act on) is trimmed to one line; hovering reveals all of it. -->
    <span class="min-w-0 truncate text-status-crit normal-case tracking-normal" title={text}>{text}</span>
  {:else}
    <span class="min-w-0 truncate" aria-live="polite">
      {$lastChecked === null ? $tr('status.ready') : $tr('status.checked', { when: $ago($lastChecked) })}
    </span>
  {/if}
  <div class="flex shrink-0 items-center gap-4">
    {#if $privacyMode}
      <!-- Always visible, so nobody records while believing addresses are hidden when they
                 are not, or forgets that the mode is on. -->
      <span
        class="flex text-fg"
        role="img"
        title="{$tr('status.streamerOn')} ({privacyChordLabel})"
        aria-label={$tr('status.streamerOn')}
      >
        <Icon name="eye" size={14} />
      </span>
    {/if}
    <span>
      {$fleetSummary.total}
      {$fleetSummary.total === 1 ? $tr('status.hostSingular') : $tr('status.hostPlural')}
    </span>
    <span class="flex items-center gap-1.5">
      <StatusDot status="ok" label={$tr('status.online')} />{$fleetSummary.online}
      {$tr('status.online')}
    </span>
    <span class="flex items-center gap-1.5">
      <StatusDot status="warn" label={$tr('status.alert')} />{$fleetSummary.alert}
      {$tr('status.alert')}
    </span>
    <span class="flex items-center gap-1.5">
      <StatusDot status="off" label={$tr('status.offline')} />{$fleetSummary.offline}
      {$tr('status.offline')}
    </span>
  </div>
</footer>
