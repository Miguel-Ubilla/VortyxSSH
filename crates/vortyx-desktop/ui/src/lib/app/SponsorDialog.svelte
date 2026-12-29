<script lang="ts">
  // Short, discreet support dialog that the sidebar footer's support button opens.
  // It states that Vortyx SSH is secure, modern and 100% open source, with no paid plans
  // or ads, then offers a GitHub star link. language — a calm light-weight
  // headline with one bold emphasis, flat hairline action rows, and a pill arrow
  // that leans on hover. Being an overlay and never the active entity, it leaves
  // the exactly-one-active invariant untouched.
  import { Icon, type GlyphName } from '#lib/ui/index.ts';
  import BrandMark from '#lib/ui/BrandMark.svelte';
  import Modal from '#lib/ui/DialogShell.svelte';
  import { sponsorDialog } from '#lib/app/sponsor.ts';
  import { openInBrowser } from '#lib/backend/browser.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';

  type Link = { icon: GlyphName; titleKey: 'support.github'; locator: string; url: string };

  const links: Link[] = [
    {
      icon: 'star',
      titleKey: 'support.github',
      locator: 'github.com/Miguel-Ubilla/VortyxSSH',
      url: 'https://github.com/Miguel-Ubilla/VortyxSSH'
    }
  ];

  async function go(url: string): Promise<void> {
    try {
      await openInBrowser(url);
    } catch (e) {
      faultBanner.set(e instanceof Error ? e.message : String(e));
    }
  }
</script>

<Modal label={$tr('support.title')} onClose={sponsorDialog.close}>
  <div class="relative p-6">
    <button
      type="button"
      class="absolute right-4 top-4 rounded-sm p-1.5 text-muted transition hover:bg-surface-inset hover:text-fg focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus"
      title={$tr('common.close')}
      aria-label={$tr('common.close')}
      onclick={sponsorDialog.close}
    >
      <Icon name="close" size={16} />
    </button>

    <div class="mb-5 flex items-center gap-2.5">
      <BrandMark size={20} />
      <span class="text-sm font-bold tracking-wide">Vortyx SSH</span>
    </div>

    <h2 class="text-xl font-light leading-snug">
      {$tr('support.headlinePrefix')}<span class="font-bold">{$tr('support.headlineBold')}</span>{$tr(
        'support.headlineSuffix'
      )}
    </h2>
    <p class="mt-3 text-sm leading-relaxed text-muted">
      {$tr('support.body')}
    </p>

    <p class="mt-5 text-[11px] font-medium uppercase tracking-[0.18em] text-faint">
      {$tr('support.section')}
    </p>

    <div class="mt-2.5 space-y-2.5">
      {#each links as link (link.url)}
        <button
          type="button"
          class="group flex w-full items-center gap-4 rounded-sm border border-line bg-surface px-4 py-3 text-left transition hover:border-line-strong hover:bg-surface-inset focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus"
          onclick={() => go(link.url)}
        >
          <span
            class="grid h-10 w-10 shrink-0 place-items-center rounded-sm border border-line text-fg transition group-hover:border-line-strong"
          >
            <Icon name={link.icon} />
          </span>
          <span class="min-w-0 flex-1">
            <span class="block text-sm font-medium">{$tr(link.titleKey)}</span>
            <span class="block truncate font-mono text-xs text-muted">{link.locator}</span>
          </span>
          <span
            class="shrink-0 text-muted transition-transform group-hover:translate-x-0.5"
            aria-hidden="true"
          >
            →
          </span>
        </button>
      {/each}
    </div>
  </div>
</Modal>
