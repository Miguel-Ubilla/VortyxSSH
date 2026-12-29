<script lang="ts">
  // Row below the top bar holding one tab for each open terminal / SFTP session, reading like
  // a browser-style tab strip. It appears only when a session exists. As this is the genuine
  // tab pattern (it switches panels), it has the tablist roles. The strip scrolls
  // horizontally rather than wrapping; selection follows activation instead of focus, since
  // switching a live terminal has a cost.
  import { Icon, StatusDot } from '#lib/ui/index.ts';
  import { activeTarget } from '#lib/app/activeTarget.ts';
  import { tabs, tabLabel, tabTitle, tabStatusDot } from '#lib/app/tabs.ts';
  import { closeSessionTab } from '#lib/app/tabNav.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';

  const isActive = (id: number): boolean => $activeTarget.kind === 'session' && $activeTarget.id === id;

  // Roving focus within the strip: ←/→ move, Home/End jump, Enter/Space activate (native).
  function moveFocus(e: KeyboardEvent): void {
    const step = { ArrowLeft: -1, ArrowRight: 1 }[e.key as 'ArrowLeft' | 'ArrowRight'];
    const edge = { Home: 0, End: -1 }[e.key as 'Home' | 'End'];
    if (step === undefined && edge === undefined) return;
    const stops = [...(e.currentTarget as HTMLElement).querySelectorAll<HTMLElement>('[role="tab"]')];
    const at = stops.indexOf(document.activeElement as HTMLElement);
    const next = step === undefined ? stops.at(edge!) : stops[(at + step + stops.length) % stops.length];
    if (!next) return;
    e.preventDefault();
    next.focus();
  }
</script>

{#if $tabs.length > 0}
  <div class="flex h-9 shrink-0 items-stretch border-b border-line bg-bg">
    <div
      role="tablist"
      aria-label={$tr('nav.sessions')}
      tabindex="-1"
      class="flex min-w-0 flex-1 overflow-x-auto [scrollbar-width:none]"
      onkeydown={moveFocus}
    >
      {#each $tabs as s (s.id)}
        {@const active = isActive(s.id)}
        <div
          class="relative flex shrink-0 items-center border-e border-line {active
            ? 'bg-surface text-fg'
            : 'text-muted hover:bg-selected hover:text-fg'}"
        >
          <button
            type="button"
            role="tab"
            id="session-tab-{s.id}"
            aria-selected={active}
            tabindex={active ? 0 : -1}
            class="flex h-full max-w-56 items-center gap-2 ps-3 pe-1 text-[13px] font-medium focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-focus"
            title={tabTitle(s)}
            aria-label={tabTitle(s)}
            onclick={() => activeTarget.activateSession(s.id)}
          >
            <StatusDot status={tabStatusDot[s.status]} size={7} />
            <Icon name={s.kind} size={14} />
            <span class="truncate">{tabLabel(s)}</span>
          </button>
          <button
            type="button"
            class="mx-1 grid size-6 place-items-center text-faint hover:bg-surface-inset hover:text-fg focus-visible:outline-2 focus-visible:outline-focus"
            title={$tr('nav.closeSession', { name: tabLabel(s) })}
            aria-label={$tr('nav.closeSession', { name: tabLabel(s) })}
            onclick={() => closeSessionTab(s.id)}
          >
            <Icon name="close" size={12} />
          </button>
          {#if active}
            <span class="absolute inset-x-0 bottom-0 border-b-2 border-accent" aria-hidden="true"></span>
          {/if}
        </div>
      {/each}
    </div>
  </div>
{/if}
