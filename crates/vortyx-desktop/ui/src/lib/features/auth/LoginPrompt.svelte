<script lang="ts">
  // Requests the login password that a connection is waiting for. The
  // server verifies it; a rejected one returns as a fresh prompt flagged `retry`.
  // The password is discarded here the moment it is sent.
  import Modal from '#lib/ui/DialogShell.svelte';
  import { Button, Icon } from '#lib/ui/index.ts';
  import { loginLabel, loginPrompt, resolveLogin } from '#lib/features/auth/login.ts';
  import { privacyMode } from '#lib/shared/privacy.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { provideLogin } from '#lib/backend/gateway.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';

  let password = $state('');
  let input = $state<HTMLInputElement>();

  // Each request gets a new, focused form. Focus is seized directly: autofocus gives way to
  // whatever currently holds it, frequently a live terminal, which would then receive the password.
  const promptId = $derived($loginPrompt?.requestId);
  $effect(() => {
    void promptId;
    password = '';
    input?.focus();
  });

  // The dialog opens without being asked: focus is returned once the last prompt closes.
  // A pre-effect, so the value is read ahead of the input taking focus.
  const open = $derived($loginPrompt !== null);
  let opener: Element | null = null;
  let form = $state<HTMLFormElement>();
  $effect.pre(() => {
    if (open) {
      opener = document.activeElement;
    } else {
      // Just when the keyboard is still in this place: a dialog opened over this one
      // retains it, otherwise its keystrokes would reach the opener (often a terminal).
      const here = document.activeElement === document.body || form?.contains(document.activeElement);
      if (here && opener instanceof HTMLElement) opener.focus();
      opener = null;
    }
  });

  async function answer(secret: string | null): Promise<void> {
    const id = promptId;
    if (id === undefined) return;
    password = '';
    // Resolved first in both cases: the answer is sent a single time. A login that quit
    // waiting (it gives up after a few minutes) rejects it; report that, or a typed
    // password would disappear without any notice.
    resolveLogin(id);
    await provideLogin(id, secret).catch(() =>
      faultBanner.set('That login stopped waiting for a password. Open it again.')
    );
  }

  function submit(): void {
    if (password) void answer(password);
  }

  const field =
    'w-full rounded-sm bg-surface-inset px-3 py-2 text-sm text-fg outline-hidden ' +
    'focus-visible:ring-2 focus-visible:ring-focus placeholder:text-faint';
</script>

{#if $loginPrompt}
  {const prompt = $derived($loginPrompt)}
  <!-- An accidental click next to it must not cancel the login. -->
  <Modal label={$tr('password.title')} onClose={() => void answer(null)} backdropCloses={false}>
    <form
      bind:this={form}
      class="space-y-4 px-5 py-4"
      onsubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      <div class="space-y-1">
        <div class="flex items-center gap-2.5">
          <Icon name="key" size={16} />
          <h2 class="min-w-0 truncate text-sm font-semibold">
            {$tr('password.heading', { host: prompt.hostName })}
          </h2>
        </div>
        <p class="break-all font-mono text-xs text-muted">
          {loginLabel(prompt.login, $privacyMode)}
        </p>
      </div>
      <label class="block space-y-1 text-xs font-medium text-muted">
        <span>{$tr('password.label')}</span>
        <input type="password" bind:this={input} bind:value={password} class={field} autocomplete="off" />
      </label>
      <p class="text-xs text-faint">
        {$tr('password.memoryHint')}
      </p>
      {#if prompt.retry}
        <p class="text-xs text-status-crit">{$tr('password.denied')}</p>
      {:else if prompt.newHostKey}
        <p class="break-all text-xs text-status-warn">
          {$tr('password.firstConnect', { key: prompt.newHostKey })}
        </p>
      {/if}
      <div class="flex justify-end gap-2">
        <Button variant="ghost" type="button" onclick={() => void answer(null)}>
          {$tr('common.cancel')}
        </Button>
        <Button variant="primary" type="submit" disabled={!password}>{$tr('password.submit')}</Button>
      </div>
    </form>
  </Modal>
{/if}
