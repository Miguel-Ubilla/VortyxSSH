<script lang="ts">
  // Requests the passphrase of an encrypted identity file. The
  // backend holds it in memory alone; in this component it is discarded right after being sent.
  import Modal from '#lib/ui/DialogShell.svelte';
  import { Button, Icon } from '#lib/ui/index.ts';
  import { unlockPrompt, resolveUnlock } from '#lib/features/auth/unlock.ts';
  import { disguiseText } from '#lib/shared/privacy.ts';
  import { answerPassphrase } from '#lib/backend/gateway.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';

  const message = (e: unknown): string => (e instanceof Error ? e.message : String(e));

  let passphrase = $state('');
  let sending = $state(false);
  let error = $state<string | null>(null);
  let input = $state<HTMLInputElement>();

  // A new, focused form for each key. It depends on the path, not on the prompt object, so a
  // repeated event for the key shown on screen does not erase what is being typed. Focus is
  // taken by force: autofocus yields to whatever already holds it, often a live terminal,
  // and that terminal would then receive the passphrase.
  const keyPath = $derived($unlockPrompt?.keyPath);
  $effect(() => {
    void keyPath;
    passphrase = '';
    error = null;
    sending = false;
    input?.focus();
  });

  // The dialog appears uninvited, often above a terminal: focus returns there once
  // the last prompt closes. Runs as a pre-effect, so it is read before the input takes it.
  const open = $derived($unlockPrompt !== null);
  let opener: Element | null = null;
  let form = $state<HTMLFormElement>();
  $effect.pre(() => {
    if (open) {
      opener = document.activeElement;
    } else {
      // Only when the keyboard is still here: a dialog opened over this one
      // retains it, otherwise its keys would reach the opener (often a terminal).
      const here = document.activeElement === document.body || form?.contains(document.activeElement);
      if (here && opener instanceof HTMLElement) opener.focus();
      opener = null;
    }
  });

  async function submit(): Promise<void> {
    // Kept across the await: a cancel in the meantime switches the dialog to another key.
    const path = keyPath;
    if (!path || sending || !passphrase) return;
    const secret = passphrase;
    passphrase = '';
    sending = true;
    error = null;
    try {
      await answerPassphrase(path, secret);
      resolveUnlock(path);
    } catch (e) {
      if (keyPath === path) error = message(e);
    } finally {
      if (keyPath === path) sending = false;
    }
  }

  function cancel(): void {
    if (keyPath) resolveUnlock(keyPath);
  }

  const field =
    'w-full rounded-sm bg-surface-inset px-3 py-2 text-sm text-fg outline-hidden ' +
    'focus-visible:ring-2 focus-visible:ring-focus placeholder:text-faint';
</script>

{#if $unlockPrompt}
  {const prompt = $derived($unlockPrompt)}
  <Modal label={$tr('passphrase.title')} onClose={cancel}>
    <form
      bind:this={form}
      class="space-y-4 px-5 py-4"
      onsubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      <div class="space-y-1">
        <div class="flex items-center gap-2.5">
          <Icon name="key" size={16} />
          <h2 class="min-w-0 truncate text-sm font-semibold">
            {$tr('passphrase.heading', { host: prompt.hostName })}
          </h2>
        </div>
        <p class="break-all font-mono text-xs text-muted">{prompt.keyPath}</p>
      </div>
      <label class="block space-y-1 text-xs font-medium text-muted">
        <span>{$tr('passphrase.label')}</span>
        <input type="password" bind:this={input} bind:value={passphrase} class={field} autocomplete="off" />
      </label>
      <p class="text-xs text-faint">
        {$tr('passphrase.memoryHint')}
      </p>
      {#if error}
        <p class="text-xs text-status-crit">{$disguiseText(error)}</p>
      {/if}
      <div class="flex justify-end gap-2">
        <Button variant="ghost" type="button" onclick={cancel}>{$tr('common.cancel')}</Button>
        <Button variant="primary" type="submit" disabled={sending || !passphrase}>
          {sending ? $tr('passphrase.unlocking') : $tr('passphrase.submit')}
        </Button>
      </div>
    </form>
  </Modal>
{/if}
