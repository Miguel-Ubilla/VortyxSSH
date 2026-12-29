<script lang="ts">
  import '../app.css';
  import { onMount } from 'svelte';
  import { wireBackendEvents } from '#lib/backend/wire.ts';
  import { reloadInventory, pollNow, applyTrayPrefs, getAppLockStatus } from '#lib/backend/gateway.ts';
  import { colorScheme } from '#lib/features/preferences/scheme.ts';
  import { lang } from '#lib/shared/lang/lang.ts';
  import { consolePalette } from '#lib/features/console/consolePalette.ts';
  import { syntaxColoring } from '#lib/features/console/syntaxColoring.ts';
  import { privacyMode } from '#lib/shared/privacy.ts';
  import { pollInterval, runPollLoop } from '#lib/features/preferences/pollInterval.ts';
  import { trayMode, syncTrayWithBackend } from '#lib/features/preferences/trayMode.ts';
  import { fleetView } from '#lib/features/fleet/fleetView.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { quitGuard, onWindowCloseRequested, quitDialog } from '#lib/app/exitGuard.ts';
  import QuitConfirm from '#lib/app/ExitGuard.svelte';
  import AppLockModal from '#lib/app/AppLockModal.svelte';

  let { children } = $props();
  let appLocked = $state(false);

  function loadAfterUnlock(): void {
    appLocked = false;
    reloadInventory().catch((err) => faultBanner.set(err instanceof Error ? err.message : String(err)));
  }

  onMount(() => {
    let stop: (() => void) | undefined;
    let tornDown = false;
    // Bring the persisted prefs in line with their canonical tauri-plugin-store values;
    // the first paint was already seeded by the synchronous localStorage mirrors (,).
    void colorScheme.hydrate();
    void lang.hydrate();
    void consolePalette.hydrate();
    void syntaxColoring.hydrate();
    void privacyMode.hydrate();
    void pollInterval.hydrate();
    void trayMode.hydrate();
    void fleetView.hydrate();
    void quitGuard.hydrate();
    // Trigger a metric refresh at the user's interval; it is re-armed if the interval changes.
    const stopPolling = runPollLoop(() => {
      void pollNow().catch(() => {});
    });
    // Until it is told, the backend has no knowledge of the tray, so a close arriving
    // before this lands still quits — there is never a hidden window lacking an icon to restore it.
    const stopTraySync = syncTrayWithBackend(
      (b) => applyTrayPrefs(b.minimizeToTray, b.closeToTray),
      (message) => faultBanner.set(message)
    );
    // Does nothing outside Tauri (e.g. a plain `vite preview`); the shell still mounts.
    // Clean up even when the layout unmounts ahead of the subscription resolving. The
    // pollers start only after listeners are attached, so no status event gets missed.
    wireBackendEvents()
      .then(async (off) => {
        if (tornDown) return off();
        stop = off;
        const locked = await getAppLockStatus().catch(() => false);
        if (tornDown) return;
        if (locked) {
          appLocked = true;
        } else {
          loadAfterUnlock();
        }
      })
      .catch(() => {});
    // Prompts before closing the window ends any live work. Without Tauri there is no window.
    let unlistenClose: (() => void) | undefined;
    import('@tauri-apps/api/window')
      .then(({ getCurrentWindow }) => {
        const win = getCurrentWindow();
        return win.onCloseRequested((e) => onWindowCloseRequested(e, win));
      })
      .then((off) => {
        if (tornDown) return off();
        unlistenClose = off;
        // The backend's liveness probe checks this before it hands the close over to the page.
        (window as { __vtxConfirmsOnClose?: boolean }).__vtxConfirmsOnClose = true;
      })
      .catch(() => {});
    return () => {
      tornDown = true;
      stop?.();
      unlistenClose?.();
      delete (window as { __vtxConfirmsOnClose?: boolean }).__vtxConfirmsOnClose;
      stopPolling();
      stopTraySync();
    };
  });
</script>

{@render children()}
{#if appLocked}
  <div class="fixed inset-0 z-40 bg-bg"></div>
  <AppLockModal onUnlocked={loadAfterUnlock} />
{/if}
{#if $quitDialog !== null}
  <QuitConfirm summary={$quitDialog} />
{/if}
