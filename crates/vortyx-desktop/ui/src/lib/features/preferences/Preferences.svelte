<script lang="ts">
  // Bare-bones settings: the light/dark theme mirrored from the sidebar, the metric
  // auto-refresh interval and the tray (tauri-plugin-store UI prefs), plus the update
  // preferences (`check_on_startup`) and a manual update check. The update prefs are
  // saved to the shared config through `write_update_prefs`; all others are frontend prefs.
  import { onMount } from 'svelte';
  import type { UpdatePrefsPayload } from '#lib/backend/contract.ts';
  import { Surface, Icon } from '#lib/ui/index.ts';
  import { colorScheme } from '#lib/features/preferences/scheme.ts';
  import { lang } from '#lib/shared/lang/lang.ts';
  import { consolePalette } from '#lib/features/console/consolePalette.ts';
  import { syntaxColoring } from '#lib/features/console/syntaxColoring.ts';
  import { PALETTE_CATALOG } from '#lib/features/console/palettes.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';
  import { privacyMode } from '#lib/shared/privacy.ts';
  import { pollInterval, POLL_CHOICES } from '#lib/features/preferences/pollInterval.ts';
  import { trayAvailability, trayMode } from '#lib/features/preferences/trayMode.ts';
  import { quitGuard } from '#lib/app/exitGuard.ts';
  import { onMacOS } from '#lib/shared/runtimeOs.ts';
  import { announceRelease } from '#lib/app/release.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { checkForRelease, getUpdatePrefs, installRelease, setUpdatePrefs } from '#lib/backend/gateway.ts';
  import { readAppVersion } from '#lib/backend/appVersion.ts';
  import BackupSection from '#lib/features/preferences/BackupSection.svelte';
  import SecuritySection from '#lib/features/preferences/SecuritySection.svelte';

  const message = (e: unknown): string => (e instanceof Error ? e.message : String(e));
  const intervalLabel = (secs: number): string => (secs < 60 ? `${secs}s` : `${secs / 60}m`);

  let releasePrefs = $state<UpdatePrefsPayload | null>(null);
  let version = $state<string | null>(null);
  type ReleaseCheck =
    | { kind: 'idle' }
    | { kind: 'checking' }
    | { kind: 'upToDate' }
    | { kind: 'available'; version: string }
    | { kind: 'error'; message: string };
  let check = $state<ReleaseCheck>({ kind: 'idle' });
  let installing = $state(false);

  onMount(async () => {
    // It is not awaited, so the update prefs never wait for it; if the read fails,
    // the row is left out.
    readAppVersion().then(
      (v) => (version = v),
      () => {}
    );
    try {
      releasePrefs = await getUpdatePrefs();
    } catch (e) {
      faultBanner.set(message(e));
    }
  });

  // Save right away; if the write fails, undo the optimistic flip. The read-modify-write
  // starts from fresh data and not from the cache taken at mount: the update banner could
  // have written a `skipVersion` out-of-band, and `write_update_prefs` overwrites the
  // entire [update] section — so writing a stale copy would wipe out that skip.
  async function toggleStartupCheck(): Promise<void> {
    if (!releasePrefs) return;
    const previous = releasePrefs;
    const wanted = !previous.checkOnStartup;
    releasePrefs = { ...previous, checkOnStartup: wanted };
    try {
      const current = await getUpdatePrefs();
      const next = { ...current, checkOnStartup: wanted };
      await setUpdatePrefs(next);
      releasePrefs = next;
    } catch (e) {
      releasePrefs = previous;
      faultBanner.set(message(e));
    }
  }

  async function runCheck(): Promise<void> {
    check = { kind: 'checking' };
    try {
      const info = await checkForRelease();
      if (info) {
        announceRelease(info); // the banner is raised as well
        check = { kind: 'available', version: info.version };
      } else {
        check = { kind: 'upToDate' };
      }
    } catch (e) {
      check = { kind: 'error', message: message(e) };
    }
  }

  async function installUpdate(): Promise<void> {
    installing = true;
    try {
      await installRelease();
    } catch (e) {
      const msg = message(e);
      check = { kind: 'error', message: msg };
      faultBanner.set(msg);
    } finally {
      installing = false;
    }
  }

  const seg =
    'rounded-sm px-3 py-1.5 text-sm transition focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus';
  const segmentState = (active: boolean): string =>
    active ? 'bg-accent text-accent-fg' : 'text-muted hover:bg-surface-inset hover:text-fg';
</script>

<section class="mx-auto min-h-full max-w-6xl p-6">
  <h1 class="mb-4 text-lg font-semibold tracking-tight">{$tr('settings.title')}</h1>

  <div class="grid grid-cols-1 gap-4 md:grid-cols-2 md:items-start">
    <div class="space-y-4">
      <!-- Look and feel -->
      <Surface class="p-5">
        <h2 class="mb-3 text-sm font-semibold">{$tr('settings.appearance')}</h2>
        <div class="space-y-4">
          <div class="flex items-center justify-between gap-4">
            <div>
              <p class="text-sm">{$tr('settings.theme')}</p>
              <p class="text-xs text-muted">{$tr('settings.themeHint')}</p>
            </div>
            <div class="flex gap-1 rounded-sm bg-surface-inset p-1">
              <button
                type="button"
                class="{seg} {segmentState($colorScheme === 'light')}"
                aria-pressed={$colorScheme === 'light'}
                onclick={() => colorScheme.set('light')}
              >
                <span class="flex items-center gap-1.5">
                  <Icon name="sun" size={14} />
                  {$tr('settings.themeLight')}
                </span>
              </button>
              <button
                type="button"
                class="{seg} {segmentState($colorScheme === 'dark')}"
                aria-pressed={$colorScheme === 'dark'}
                onclick={() => colorScheme.set('dark')}
              >
                <span class="flex items-center gap-1.5">
                  <Icon name="moon" size={14} />
                  {$tr('settings.themeDark')}
                </span>
              </button>
            </div>
          </div>

          <div class="flex items-center justify-between gap-4 border-t border-line pt-4">
            <div>
              <p class="text-sm">{$tr('settings.language')}</p>
              <p class="text-xs text-muted">{$tr('settings.languageHint')}</p>
            </div>
            <div class="flex gap-1 rounded-sm bg-surface-inset p-1">
              <button
                type="button"
                class="{seg} {segmentState($lang === 'en')}"
                aria-pressed={$lang === 'en'}
                onclick={() => lang.set('en')}
              >
                English
              </button>
              <button
                type="button"
                class="{seg} {segmentState($lang === 'es')}"
                aria-pressed={$lang === 'es'}
                onclick={() => lang.set('es')}
              >
                Español
              </button>
            </div>
          </div>

          <div class="space-y-2.5 border-t border-line pt-4">
            <div>
              <p class="text-sm">{$tr('settings.terminalTheme')}</p>
              <p class="text-xs text-muted">{$tr('settings.terminalThemeHint')}</p>
            </div>
            <div class="flex flex-wrap gap-1.5 rounded-sm bg-surface-inset p-1.5">
              {#each PALETTE_CATALOG as opt (opt.id)}
                <button
                  type="button"
                  class="{seg} flex items-center gap-2 {segmentState($consolePalette === opt.id)}"
                  aria-pressed={$consolePalette === opt.id}
                  onclick={() => consolePalette.set(opt.id)}
                >
                  <span
                    class="inline-flex h-3.5 w-3.5 items-center justify-center rounded-sm border border-white/20"
                    style:background-color={opt.bg}
                  >
                    <span class="h-1.5 w-1.5 rounded-sm" style:background-color={opt.fg}></span>
                  </span>
                  <span>{opt.name}</span>
                </button>
              {/each}
            </div>
          </div>

          <div class="flex items-center justify-between gap-4 border-t border-line pt-4">
            <div class="min-w-0">
              <p class="text-sm">{$tr('settings.terminalHighlight')}</p>
              <p class="text-xs text-muted">{$tr('settings.terminalHighlightHint')}</p>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={$syntaxColoring}
              aria-label={$tr('settings.terminalHighlight')}
              onclick={() => syntaxColoring.toggle()}
              class="relative h-6 w-11 shrink-0 rounded-sm transition focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus {$syntaxColoring
                ? 'bg-accent'
                : 'bg-surface-inset'}"
            >
              <span
                class="absolute top-0.5 h-5 w-5 rounded-sm bg-surface shadow-soft transition-[left] {$syntaxColoring
                  ? 'left-[1.375rem]'
                  : 'left-0.5'}"
              ></span>
            </button>
          </div>
        </div>
      </Surface>

      <!-- Privacy section -->
      <Surface class="p-5">
        <h2 class="mb-3 text-sm font-semibold">{$tr('settings.privacy')}</h2>
        <div class="flex items-center justify-between gap-4">
          <div class="min-w-0">
            <p class="text-sm">{$tr('settings.streamerMode')}</p>
            <p class="text-xs text-muted">
              {$tr('settings.streamerModeHint')}
            </p>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={$privacyMode}
            aria-label={$tr('settings.streamerMode')}
            onclick={() => privacyMode.toggle()}
            class="relative h-6 w-11 shrink-0 rounded-sm transition focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus {$privacyMode
              ? 'bg-accent'
              : 'bg-surface-inset'}"
          >
            <span
              class="absolute top-0.5 h-5 w-5 rounded-sm bg-surface shadow-soft transition-[left] {$privacyMode
                ? 'left-[1.375rem]'
                : 'left-0.5'}"
            ></span>
          </button>
        </div>
      </Surface>

      <!-- Dashboard section -->
      <Surface class="p-5">
        <h2 class="mb-3 text-sm font-semibold">{$tr('settings.dashboard')}</h2>
        <div class="flex items-center justify-between gap-4">
          <div>
            <p class="text-sm">{$tr('settings.autoRefresh')}</p>
            <p class="text-xs text-muted">{$tr('settings.autoRefreshHint')}</p>
          </div>
          <div class="flex flex-wrap justify-end gap-1 rounded-sm bg-surface-inset p-1">
            {#each POLL_CHOICES as secs (secs)}
              <button
                type="button"
                class="{seg} tabular-nums {segmentState($pollInterval === secs)}"
                aria-pressed={$pollInterval === secs}
                onclick={() => pollInterval.set(secs)}
              >
                {intervalLabel(secs)}
              </button>
            {/each}
          </div>
        </div>
      </Surface>

      <!-- Window: with the tray, sessions and tunnels stay up even when no window is shown.
         macOS offers no minimize event to hook into, and leaves minimized windows in the Dock. -->
    </div>

    <div class="space-y-4">
      <Surface class="p-5">
        <h2 class="mb-3 text-sm font-semibold">{$tr('settings.window')}</h2>
        <div class="space-y-4">
          {#if !onMacOS}
            {@render traySwitch(
              $tr('settings.minimizeToTray'),
              $trayAvailability.available && !$trayAvailability.minimize
                ? $tr('settings.minimizeToTrayWayland')
                : $tr('settings.minimizeToTrayHint'),
              $trayMode.minimizeToTray && $trayAvailability.minimize,
              $trayAvailability.minimize,
              () => trayMode.update({ minimizeToTray: !$trayMode.minimizeToTray })
            )}
          {/if}
          {@render traySwitch(
            onMacOS ? $tr('settings.closeToMenuBar') : $tr('settings.closeToTray'),
            $tr('settings.closeToTrayHint'),
            $trayMode.closeToTray && $trayAvailability.available,
            $trayAvailability.available,
            () => trayMode.update({ closeToTray: !$trayMode.closeToTray })
          )}
          {#if !$trayAvailability.available}
            <p class="text-xs text-status-warn">
              {$tr('settings.noTray')}
            </p>
          {:else if $trayMode.minimizeToTray || $trayMode.closeToTray}
            <!-- On some desktops tray icons are hidden from view (GNOME lacking the AppIndicator
               extension, an overflow menu); launching a second time always locates the window. -->
            <p class="text-xs text-muted">
              {$tr('settings.trayHiddenHint')}
            </p>
          {/if}
          {@render traySwitch(
            $tr('settings.askBeforeQuitting'),
            $tr('settings.askBeforeQuittingHint'),
            $quitGuard,
            true,
            () => quitGuard.toggle()
          )}
        </div>
      </Surface>

      <!-- Update settings -->
      <Surface class="p-5">
        <h2 class="mb-3 text-sm font-semibold">{$tr('settings.updates')}</h2>
        <div class="space-y-4">
          <div class="flex items-center justify-between gap-4">
            <div>
              <p class="text-sm">{$tr('settings.checkOnStartup')}</p>
              <p class="text-xs text-muted">{$tr('settings.checkOnStartupHint')}</p>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={releasePrefs?.checkOnStartup ?? false}
              aria-label={$tr('settings.checkOnStartup')}
              disabled={!releasePrefs}
              onclick={toggleStartupCheck}
              class="relative h-6 w-11 shrink-0 rounded-sm transition disabled:opacity-50 focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus {releasePrefs?.checkOnStartup
                ? 'bg-accent'
                : 'bg-surface-inset'}"
            >
              <span
                class="absolute top-0.5 h-5 w-5 rounded-sm bg-surface shadow-soft transition-[left] {releasePrefs?.checkOnStartup
                  ? 'left-[1.375rem]'
                  : 'left-0.5'}"
              ></span>
            </button>
          </div>

          <div class="flex items-center justify-between gap-4 border-t border-line pt-4">
            <div class="min-w-0">
              <p class="text-sm">{$tr('settings.manualCheck')}</p>
              <p class="text-xs text-muted">
                {#if check.kind === 'checking'}{$tr('settings.checking')}
                {:else if check.kind === 'upToDate'}{$tr('settings.upToDate')}
                {:else if check.kind === 'available'}{$tr('settings.releaseAvailable', {
                    version: check.version
                  })}
                {:else if check.kind === 'error'}{check.message}
                {:else}{$tr('settings.checkGithub')}
                {/if}
              </p>
            </div>
            <div class="flex shrink-0 items-center gap-2">
              {#if check.kind === 'available'}
                <button
                  type="button"
                  class="inline-flex shrink-0 items-center gap-1.5 rounded-sm bg-accent px-4 py-1.5 text-sm text-accent-fg transition hover:opacity-90 disabled:opacity-50 focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus"
                  disabled={installing}
                  onclick={installUpdate}
                >
                  <Icon name="download" size={14} />
                  {installing ? $tr('update.installing') : $tr('update.download')}
                </button>
              {/if}
              <button
                type="button"
                class="inline-flex shrink-0 items-center gap-1.5 rounded-sm border border-line-strong px-4 py-1.5 text-sm text-fg transition hover:bg-accent hover:text-accent-fg disabled:opacity-50 focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus"
                disabled={check.kind === 'checking' || installing}
                onclick={runCheck}
              >
                <Icon name="refresh" size={14} />
                {$tr('settings.checkNow')}
              </button>
            </div>
          </div>
        </div>
      </Surface>

      <SecuritySection />

      <BackupSection currentVersion={version} />

      <!-- About: the text can be selected, so the version can be pasted in a bug report -->
      {#if version}
        <Surface class="p-5">
          <h2 class="mb-3 text-sm font-semibold">{$tr('settings.about')}</h2>
          <div class="space-y-2">
            <div class="flex items-center justify-between gap-4">
              <p class="text-sm">{$tr('settings.version')}</p>
              <p class="select-text text-sm tabular-nums text-muted">{version}</p>
            </div>
            <p class="text-xs text-muted">{$tr('settings.aboutStack')}</p>
          </div>
        </Surface>
      {/if}
    </div>
  </div>
</section>

{#snippet traySwitch(label: string, hint: string, on: boolean, enabled: boolean, toggle: () => void)}
  <div class="flex items-center justify-between gap-4">
    <div class="min-w-0">
      <p class="text-sm">{label}</p>
      <p class="text-xs text-muted">{hint}</p>
    </div>
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label}
      disabled={!enabled}
      onclick={toggle}
      class="relative h-6 w-11 shrink-0 rounded-sm transition disabled:opacity-50 focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus {on
        ? 'bg-accent'
        : 'bg-surface-inset'}"
    >
      <span
        class="absolute top-0.5 h-5 w-5 rounded-sm bg-surface shadow-soft transition-[left] {on
          ? 'left-[1.375rem]'
          : 'left-0.5'}"
      ></span>
    </button>
  </div>
{/snippet}
