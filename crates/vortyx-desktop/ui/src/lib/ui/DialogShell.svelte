<script lang="ts">
  // A modal sheet built on the native <dialog>: the browser supplies the top layer, the
  // inert page, focus containment, Esc and focus return. The content is passed in; the
  // chrome sits in `dialog.sheet` (app.css). Dialogs may stack (the passphrase prompt
  // opens above any other): the top layer orders them by when they were opened, and
  // `modalFlags` informs the global hotkeys that a modal is showing.
  import { onDestroy, type Snippet } from 'svelte';
  import { modalFlags } from '#lib/app/modalFlags.ts';

  let {
    label,
    onClose,
    backdropCloses = true,
    wide = false,
    tall = false,
    children
  }: {
    label: string;
    onClose: () => void;
    backdropCloses?: boolean;
    wide?: boolean;
    tall?: boolean;
    children: Snippet;
  } = $props();

  const token = Symbol('sheet');
  modalFlags.update((open) => [...open, token]);
  onDestroy(() => modalFlags.update((open) => open.filter((t) => t !== token)));

  // The sheet goes away by being removed rather than through `close()`, so the browser never
  // returns focus: note which element held it and put it back on the way out.
  const open = (sheet: HTMLDialogElement): (() => void) => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (!sheet.open) sheet.showModal();
    return () => {
      if (opener?.isConnected) opener.focus();
    };
  };

  // Check the pointer position, not the target: the dialog is also the target for its own padding.
  const outside = (e: PointerEvent, sheet: HTMLDialogElement): boolean => {
    const box = sheet.getBoundingClientRect();
    return e.clientX < box.left || e.clientX > box.right || e.clientY < box.top || e.clientY > box.bottom;
  };
  let pressedOutside = false;
</script>

<dialog
  {@attach open}
  class={['sheet', wide && 'wide', tall && 'tall']}
  aria-label={label}
  oncancel={(e) => {
    e.preventDefault();
    onClose();
  }}
  onpointerdown={(e) => (pressedOutside = backdropCloses && outside(e, e.currentTarget))}
  onpointerup={(e) => {
    // Both press and release must be outside, so a selection drag that ends on the backdrop is kept.
    if (pressedOutside && outside(e, e.currentTarget)) onClose();
    pressedOutside = false;
  }}
>
  {@render children()}
</dialog>
