<script lang="ts">
  // A terminal tab that is live. There is one instance for each terminal session, and it
  // stays mounted throughout the session's life — hidden rather than destroyed when
  // another entity is active — so scrollback and the byte stream outlive tab switches.
  // Raw output comes in through a per-session outputChannel; keystrokes and resizes
  // return via the terminal commands. It subscribes to the theme store and re-themes live.
  import '@xterm/xterm/css/xterm.css';
  import { onMount, onDestroy } from 'svelte';
  import { get } from 'svelte/store';
  import type { Terminal } from '@xterm/xterm';
  import type { FitAddon } from '@xterm/addon-fit';
  import { Channel } from '@tauri-apps/api/core';
  import { colorScheme } from '#lib/features/preferences/scheme.ts';
  import { consolePalette } from '#lib/features/console/consolePalette.ts';
  import { syntaxColoring } from '#lib/features/console/syntaxColoring.ts';
  import { toXtermTheme } from '#lib/features/console/palettes.ts';
  import { colorizeOutput } from '#lib/features/console/colorize.ts';
  import { tabs, type Tab } from '#lib/app/tabs.ts';
  import { closeSessionTab } from '#lib/app/tabNav.ts';
  import { hasShellEnded } from '#lib/backend/dispatch.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { modalFlags } from '#lib/app/modalFlags.ts';
  import { commandSearch } from '#lib/app/commandSearch.ts';
  import { isPrivacyChord } from '#lib/app/chords.ts';
  import { activeTarget } from '#lib/app/activeTarget.ts';
  import { openShell, writeShell, resizeShell, closeShell, pasteToShell } from '#lib/backend/gateway.ts';
  import { needsTopFade } from '#lib/features/console/fade.ts';
  import {
    splitIntoChunks,
    dismissesEndedTab,
    isCopyChord,
    remapLayout
  } from '#lib/features/console/input.ts';
  import { onMacOS, onWindows } from '#lib/shared/runtimeOs.ts';
  import TerminalMenu from '#lib/features/console/TerminalMenu.svelte';
  import type { ShellChunk } from '#lib/backend/contract.ts';

  let { session, active }: { session: Tab; active: boolean } = $props();

  // The Nerd Font families are placed after the generic `monospace`, and not just after
  // the named system ones: that named list only applies to macOS/Windows, so on a Linux
  // desktop a patched font ahead of the generic would turn into the terminal's Latin
  // face and derive its cell size from itself. Per-character fallback goes on beyond a
  // generic family, so the Private Use Area glyphs (starship, powerlevel10k,
  // eza --icons) still get to the tail. In the tail, single-width variants lead — Nerd
  // Fonts v3 gives icons double width in the bare family and one cell in its `Mono` twin.
  const MONO_STACK =
    'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace, ' +
    '"Symbols Nerd Font Mono", "Symbols Nerd Font", "MesloLGS NF", ' +
    '"JetBrainsMono Nerd Font Mono", "JetBrainsMono Nerd Font", ' +
    '"Hack Nerd Font Mono", "Hack Nerd Font", ' +
    '"FiraCode Nerd Font Mono", "FiraCode Nerd Font"';
  // A single encoder serves the keystroke hot path, rather than one per input event.
  const UTF8_ENCODER = new TextEncoder();

  // A big paste comes in as one onData; passing it as a single number[] would freeze
  // the UI thread. It is divided into bounded chunks, each awaited so painting can
  // happen in between; a serialization chain keeps all input strictly ordered across events.
  let writeQueue: Promise<void> = Promise.resolve();
  function forwardInput(bytes: Uint8Array): void {
    if (shellId == null || bytes.length === 0 || ended()) return;
    writeQueue = writeQueue.then(async () => {
      for (const chunk of splitIntoChunks(bytes)) {
        if (destroyed || shellId == null) return;
        try {
          await writeShell(shellId, Array.from(chunk));
        } catch {
          // If a write fails, abandon this input instead of sending a stream with gaps.
          return;
        }
      }
    });
  }

  /** Neither a dialog nor the palette has the keyboard: keystrokes intended for a key
   *  passphrase must never get to the shell. */
  function inputUnclaimed(): boolean {
    return get(modalFlags).length === 0 && !get(commandSearch).open;
  }

  /** The remote end terminated the session: the tab remains for its final output, and
   *  the backend has nothing more to write or resize. It reads from the store, since a
   *  late outputChannel message can still arrive after the exit. */
  function ended(): boolean {
    return get(tabs).some((s) => s.id === session.id && s.status === 'closed');
  }

  // Where the context menu is open, or null: set by a right-click on the terminal.
  let menuAnchor = $state<{ x: number; y: number } | null>(null);
  let selectionToCopy = $state(false);

  function openMenu(e: MouseEvent): void {
    if (!term || ended() || !inputUnclaimed()) return;
    // A program that captures the mouse (vim, tmux) owns the right button; Shift takes it
    // back, as in other terminals.
    if (term.modes.mouseTrackingMode !== 'none' && !e.shiftKey) return;
    e.preventDefault();
    // Opened from the keyboard (Menu key, Shift+F10) the event has no pointer position.
    const keyboard = e.clientX === 0 && e.clientY === 0;
    const box = container.getBoundingClientRect();
    selectionToCopy = !!term.hasSelection();
    menuAnchor = keyboard ? { x: box.left + 24, y: box.top + 24 } : { x: e.clientX, y: e.clientY };
  }

  function copySelection(): void {
    if (!term?.hasSelection()) return;
    navigator.clipboard.writeText(term.getSelection()).catch((err) => {
      faultBanner.set(`Copy failed: ${err instanceof Error ? err.message : String(err)}`);
    });
  }

  /** Paste the clipboard at the prompt. WebKitGTK is asked to paste into the focused terminal,
   *  as the layout fallback does; elsewhere the clipboard is read directly, since the backend's
   *  paste command only exists on Linux. */
  function pasteClipboard(): void {
    term?.focus();
    const fail = (err: unknown) =>
      faultBanner.set(`Paste failed: ${err instanceof Error ? err.message : String(err)}`);
    if (onMacOS || onWindows) {
      navigator.clipboard
        .readText()
        .then((text) => term?.paste(text))
        .catch(fail);
    } else {
      pasteToShell().catch(fail);
    }
  }

  /** Writes a snippet at the prompt the way a paste would, honouring bracketed paste so that
   *  nothing runs until the user presses Enter. */
  function insertSnippet(text: string): void {
    term?.paste(text);
  }

  let container: HTMLDivElement;
  let term: Terminal | undefined;
  let fitPlugin: FitAddon | undefined;
  let shellId: number | undefined;
  let destroyed = false;
  let connected = false;
  let ready = $state(false);
  let unwatchScheme: (() => void) | undefined;
  let unwatchPalette: (() => void) | undefined;
  const paneBackground = $derived(toXtermTheme($colorScheme, $consolePalette).background);
  let sizeWatcher: ResizeObserver | undefined;
  let fitQueued = false;
  // The fade at the top edge melts scrolledBack output into that edge, yet never the
  // live prompt: following `clear`/Ctrl+L the cursor goes back to the top, so the fade
  // has to lift there (see terminalFade). It is also recomputed after each write, as
  // those resets shift the viewport without firing onScroll.
  let scrolledBack = $state(false);
  function trackScrollback(): void {
    const buf = term?.buffer.active;
    scrolledBack = !!buf && needsTopFade(buf.viewportY, buf.baseY, buf.cursorY);
  }

  /** Size the terminal to its container and inform the backend, but just while visible —
   *  a hidden (display:none) container measures 0, so it is refitted once shown. */
  function fitQuietly(): void {
    if (!term || !fitPlugin || !active) return;
    try {
      fitPlugin.fit();
    } catch {
      return;
    }
    if (shellId != null && !ended()) void resizeShell(shellId, term.cols, term.rows).catch(() => {});
  }

  function queueFit(): void {
    if (fitQueued) return;
    fitQueued = true;
    requestAnimationFrame(() => {
      fitQueued = false;
      fitQuietly();
    });
  }

  onMount(() => {
    void (async () => {
      const [{ Terminal }, { FitAddon }] = await Promise.all([
        import('@xterm/xterm'),
        import('@xterm/addon-fit')
      ]);
      if (destroyed) return;

      term = new Terminal({
        fontFamily: MONO_STACK,
        fontSize: 13,
        cursorBlink: true,
        scrollback: 5000
      });
      fitPlugin = new FitAddon();
      term.loadAddon(fitPlugin);
      term.open(container);
      term.onScroll(trackScrollback);

      // The top guard against theme regressions: whenever the store flips, the matching
      // xterm theme is pushed to this terminal — already-open ones included. Its
      // synchronous first call (pre-paint) likewise establishes the initial theme.
      unwatchScheme = colorScheme.subscribe((t) => {
        if (term) term.options.theme = toXtermTheme(t, get(consolePalette));
      });
      unwatchPalette = consolePalette.subscribe((tt) => {
        if (term) term.options.theme = toXtermTheme(get(colorScheme), tt);
      });

      // Send raw output into xterm. The outputChannel is typed `number[]`, yet the raw
      // path really delivers an `ArrayBuffer`; `Uint8Array` can wrap either.
      const utf8Decoder = new TextDecoder('utf-8');
      const outputChannel = new Channel<ShellChunk>();
      outputChannel.onmessage = (msg) => {
        if (!term) return;
        if (!connected) {
          connected = true;
          // A big first chunk is transported asynchronously and may arrive after the exit.
          if (!ended()) tabs.setStatus(session.id, 'connected');
        }
        const bytes = new Uint8Array(msg as unknown as ArrayBuffer);
        if (get(syntaxColoring) && term.buffer.active.type !== 'alternate') {
          const text = utf8Decoder.decode(bytes, { stream: true });
          term.write(colorizeOutput(text), trackScrollback);
        } else {
          term.write(bytes, trackScrollback);
        }
      };

      // Fit prior to opening, so the remote PTY begins at the visible size.
      fitQuietly();
      const id = await openShell(session.hostName, term.cols || 80, term.rows || 24, outputChannel);
      if (destroyed) {
        void closeShell(id).catch(() => {});
        return;
      }
      shellId = id;
      tabs.setTermId(session.id, id);
      // The remote might have exited already before this id got recorded (fast-fail
      // connect race): shell-ended could not match the tab, so it is settled here.
      const exited = hasShellEnded(id);
      if (exited === false) {
        closeSessionTab(session.id);
        return;
      }
      if (exited) tabs.setStatus(session.id, 'closed');

      // Copy claims Ctrl+Shift+C regardless of whether something is selected, so the
      // chord never gets to the shell. Returning false merely keeps xterm out of it; it
      // is up to us to stop the default. The write takes place inside the keydown, as
      // WebKit demands.
      term.attachCustomKeyEventHandler((e) => {
        // The streamer chord is the window's (AppShell), never the shell's, where a ^S
        // would halt its output.
        if (isPrivacyChord(e)) return false;
        if (isCopyChord(e, onMacOS)) {
          e.preventDefault();
          if (term?.hasSelection()) {
            navigator.clipboard.writeText(term.getSelection()).catch((err) => {
              faultBanner.set(`Copy failed: ${err instanceof Error ? err.message : String(err)}`);
            });
          }
          return false;
        }
        // A session that has ended accepts no input: Enter or Esc closes the tab, and
        // xterm receives no other key (`forwardInput` discards whatever still slips by).
        if (ended()) {
          if (dismissesEndedTab(e)) {
            e.preventDefault();
            closeSessionTab(session.id);
          } else if (e.type === 'keydown' && e.key === 'Tab') {
            // xterm no longer handles Tab here, and moving focus away from the terminal
            // would give the Enter that closes the tab to a button.
            e.preventDefault();
          }
          return false;
        }
        // With a non-Latin layout WebKitGTK reports no key name; the physical key is used instead.
        const fallback = remapLayout(e);
        if (!fallback) return true;
        // Just as xterm does for a key it handles: nothing else reacts to it.
        e.preventDefault();
        e.stopPropagation();
        if (fallback.kind === 'control') {
          term?.input(fallback.data);
        } else {
          pasteToShell().catch((err) => {
            faultBanner.set(`Paste failed: ${err instanceof Error ? err.message : String(err)}`);
          });
        }
        return false;
      });
      // Typed text and pastes are UTF-8; onBinary delivers raw 8-bit sequences
      // (e.g. legacy mouse reporting) that have to pass byte-for-byte, without re-encoding.
      term.onData((data) => forwardInput(UTF8_ENCODER.encode(data)));
      term.onBinary((data) => forwardInput(Uint8Array.from(data, (ch) => ch.charCodeAt(0) & 0xff)));

      sizeWatcher = new ResizeObserver(() => queueFit());
      sizeWatcher.observe(container);

      ready = true;
      if (active && inputUnclaimed()) term.focus();
    })().catch((err) => {
      // `shell_attach` itself failed (for instance, the session could not be spawned): no
      // PtyExited follows, so the tab is marked failed here instead of being left hanging.
      faultBanner.set(err instanceof Error ? err.message : String(err));
      tabs.setStatus(session.id, 'failed');
    });
  });

  onDestroy(() => {
    destroyed = true;
    unwatchScheme?.();
    unwatchPalette?.();
    sizeWatcher?.disconnect();
    // Safe to repeat: a teardown caused by a remote exit already released this id in the backend.
    if (shellId != null) void closeShell(shellId).catch(() => {});
    term?.dispose();
    // Clear it so a byte still in flight (destroyed-before-open race) cannot write into
    // a disposed terminal — the `if (!term)` guard in the outputChannel callback then bails out.
    term = undefined;
  });

  // On becoming visible: a hidden container measured 0, so refit and grab focus. The
  // same applies when a dialog or the palette closes, and when the active tab is clicked
  // again, which shifts focus to the tab with `active` unchanged. The keyboard check is
  // done inside the frame, because a dialog may open ahead of it.
  $effect(() => {
    if (active && ready) {
      void [$modalFlags, $commandSearch, $activeTarget];
      requestAnimationFrame(() => {
        fitQuietly();
        if (inputUnclaimed()) term?.focus();
        trackScrollback();
      });
    }
  });
</script>

<!-- bg-surface paints the area behind the macOS traffic lights (no seam). Text selection
     remains disabled across the app (app.css); the terminal is the sole selectable
     surface, managed by xterm's own selection (not CSS). -->
<div
  class="absolute inset-0 overflow-hidden bg-surface {active ? '' : 'hidden'}"
  style:background-color={paneBackground}
  oncontextmenu={openMenu}
  role="presentation"
>
  <!-- The inset comes from this wrapper and not the xterm host: padding on the element
       xterm mounts into makes FitAddon oversize, pushing the last row beneath the status
       bar. The top inset keeps clear of the macOS traffic-light strip; the bottom gap
       keeps clear of the footer. -->
  <div class="h-full w-full" style="padding: 0.75rem 0.5rem 1rem;">
    <div bind:this={container} class={['h-full w-full', { 'term-fade': scrolledBack }]}></div>
  </div>
</div>

<TerminalMenu
  hostName={session.hostName}
  anchor={menuAnchor}
  canCopy={selectionToCopy}
  onCopy={copySelection}
  onPaste={pasteClipboard}
  onInsert={insertSnippet}
  onDone={() => {
    menuAnchor = null;
    term?.focus();
  }}
/>

<style>
  /* Scrolled output melts into the top edge rather than being hard-clipped (active only
     while scrolledBack, so the first line stays sharp). black/transparent are mask alphas. */
  .term-fade {
    -webkit-mask-image: linear-gradient(to bottom, transparent, black 2.25rem);
    mask-image: linear-gradient(to bottom, transparent, black 2.25rem);
  }
</style>
