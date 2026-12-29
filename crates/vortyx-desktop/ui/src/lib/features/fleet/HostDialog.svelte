<script lang="ts">
  // Form for adding/editing a host. It always writes a manual entry: editing an
  // SSH-config import adopts it and leaves ~/.ssh/config untouched. Validation goes through
  // `formToDraft`; on submit the parent saves and reloads, and a rejected save
  // is shown inline without closing. Semantic tokens exclusively.
  import { onMount, tick } from 'svelte';
  import type { HostDraftPayload } from '#lib/backend/contract.ts';
  import { Button, Icon } from '#lib/ui/index.ts';
  import Modal from '#lib/ui/DialogShell.svelte';
  import Select from '#lib/ui/Picker.svelte';
  import { onWindows } from '#lib/shared/runtimeOs.ts';
  import { vaultKeys, reloadVaultKeys } from '#lib/features/vault/vaultKeys.ts';
  import { tr } from '#lib/shared/lang/catalog.ts';
  import { ICON_ACCEPT, readIcon } from '#lib/features/fleet/hostIcon.ts';
  import { disguiseAddress, disguiseHost, disguiseText, privacyMode } from '#lib/shared/privacy.ts';
  import {
    wrapIpv6,
    blankTunnelRow,
    formToDraft,
    type HostFormState
  } from '#lib/features/fleet/draftForm.ts';

  let {
    mode,
    initial,
    previousName,
    imported = false,
    onSubmit,
    onCancel
  }: {
    mode: 'add' | 'edit';
    initial: HostFormState;
    previousName?: string;
    /** An `~/.ssh/config` import is being edited, so the save is an adoption — state it. */
    imported?: boolean;
    onSubmit: (input: HostDraftPayload, previousName: string | undefined) => Promise<void>;
    onCancel: () => void;
  } = $props();

  // Initialised a single time from `initial`; the editor is remounted on every open, so the
  // prop cannot change beneath a live instance.
  // svelte-ignore state_referenced_locally
  let fields = $state<HostFormState>({ ...initial });
  let ownKeyChosen = $state(false);

  const keyModeChosen = $derived.by(() => {
    if (ownKeyChosen) return '__custom__';
    if (!fields.identityFile) return '';
    if ($vaultKeys.some((k) => k.path === fields.identityFile)) return fields.identityFile;
    return '__custom__';
  });

  onMount(() => {
    reloadVaultKeys().catch(() => {});
  });
  let error = $state<string | null>(null);
  let submitting = $state(false);
  let iconPicker = $state<HTMLInputElement>();
  let nameField = $state<HTMLInputElement>();
  let hostnameField = $state<HTMLInputElement>();
  let userField = $state<HTMLInputElement>();
  let listenFields = $state<HTMLInputElement[]>([]);

  // With streamer mode on, an address that existed when the form opened displays its disguise,
  // read-only, until Reveal; a reveal holds while this form is open (it is remounted on each
  // open) and streamer mode remains on. Whatever the user adds or types belongs to them and stays
  // editable, so a field never becomes read-only under their cursor, even if the mode is
  // turned on mid-edit. A field that the disguise leaves unchanged (a bare port, localhost) is
  // not held, so editing it never consumes a Reveal.
  let revealed = $state(false);
  const hide = $derived($privacyMode && !revealed);
  $effect(() => {
    if (!$privacyMode) revealed = false;
  });
  // svelte-ignore state_referenced_locally
  let lockedHostname = $state(disguiseHost(initial.hostname) !== initial.hostname);
  // Runs alongside `fields.forwards`.
  // svelte-ignore state_referenced_locally
  let lockedRows = $state(
    initial.forwards.map((r) => ({
      local: disguiseListen(r.local) !== r.local,
      remote: disguiseAddress(r.remoteHost) !== r.remoteHost
    }))
  );
  const hostnameDisguised = $derived(hide && lockedHostname);
  const firstLockedRow = $derived(lockedRows.findIndex((r) => r.local || r.remote));

  async function reveal(target: () => HTMLInputElement | undefined): Promise<void> {
    revealed = true;
    await tick();
    target()?.focus();
  }

  /** `[address:]port` where the address is disguised, the way the card displays a forward. */
  function disguiseListen(raw: string): string {
    const i = raw.lastIndexOf(':');
    if (i < 0) return raw;
    return `${wrapIpv6(disguiseAddress(raw.slice(0, i).replace(/^\[(.*)\]$/, '$1')))}${raw.slice(i)}`;
  }

  // The name is the key on disk; a rename cannot bring backend-only secrets over the
  // boundary, so while editing it is immutable — to rename, delete and add again. Focus
  // the first editable field to match.
  onMount(() => (mode === 'add' ? nameField : hostnameDisguised ? userField : hostnameField)?.focus());

  async function pickIcon(e: Event & { currentTarget: HTMLInputElement }): Promise<void> {
    const input = e.currentTarget;
    const file = input.files?.[0];
    // Cleared so that picking the same file again, after removing it, still fires.
    input.value = '';
    if (!file) return;
    try {
      fields.icon = await readIcon(file);
      error = null;
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    }
  }

  async function save(): Promise<void> {
    const result = formToDraft(fields);
    if (!result.ok) {
      error = result.error;
      return;
    }
    error = null;
    submitting = true;
    try {
      await onSubmit(result.input, previousName);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      submitting = false;
    }
  }

  // When editing, the DTO leaves out identity/password, so the fields begin empty and mean
  // "keep the stored value"; when adding they mean "none".
  const secretNote = $derived(mode === 'edit' ? 'Leave blank to keep the current value' : undefined);

  const label = 'block space-y-1 text-xs font-medium text-muted';
  const tunnelGrid = 'grid grid-cols-[8.5rem,1fr,4.5rem,1.75rem] items-center gap-2';
  const smallButtonClass =
    'inline-flex items-center gap-1 rounded-sm border border-line px-2 py-0.5 text-xs text-muted transition ' +
    'hover:border-line-strong hover:bg-accent hover:text-accent-fg ' +
    'focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus';
  const field =
    'w-full rounded-sm bg-surface-inset px-3 py-2 text-sm text-fg outline-hidden ' +
    'focus-visible:ring-2 focus-visible:ring-focus placeholder:text-faint';
  const disguisedField = 'cursor-default text-muted';
</script>

<Modal label={mode === 'add' ? 'Add host' : 'Edit host'} onClose={onCancel}>
  <form
    onsubmit={(e) => {
      e.preventDefault();
      void save();
    }}
    class="flex min-h-0 flex-col"
  >
    <header class="border-b border-line px-5 py-3.5">
      <h2 class="text-sm font-semibold">
        {mode === 'add' ? $tr('hostEditor.addTitle') : $tr('hostEditor.editTitle')}
      </h2>
    </header>

    <div class="min-h-0 flex-1 space-y-3.5 overflow-y-auto px-5 py-4">
      {#if imported}
        <p class="rounded-sm bg-surface-inset px-3 py-2 text-xs text-muted">
          {$tr('hostEditor.importedNotice')}
        </p>
      {/if}
      <label class={label}>
        <span>{$tr('hostEditor.name')}</span>
        <input
          bind:this={nameField}
          bind:value={fields.name}
          class="{field} {mode === 'edit' ? 'cursor-not-allowed text-muted' : ''}"
          placeholder="web-prod-1"
          readonly={mode === 'edit'}
          title={mode === 'edit' ? 'To rename, delete this host and add it again' : undefined}
        />
      </label>

      <div class="flex items-end gap-2">
        <label class="{label} min-w-0 flex-1">
          <span>Hostname / IP</span>
          <input
            bind:this={hostnameField}
            bind:value={
              () => (hostnameDisguised ? disguiseHost(fields.hostname) : fields.hostname),
              (v) => {
                fields.hostname = v;
                lockedHostname = false;
              }
            }
            readonly={hostnameDisguised}
            class="{field} font-mono {hostnameDisguised ? disguisedField : ''}"
            placeholder="10.0.0.1"
          />
        </label>
        {#if hostnameDisguised}
          <button
            type="button"
            class="{smallButtonClass} mb-1.5 shrink-0"
            onclick={() => reveal(() => hostnameField)}
          >
            Reveal
          </button>
        {/if}
      </div>

      <div class="grid grid-cols-[1fr,7rem] gap-3">
        <label class={label}>
          <span>{$tr('hostEditor.user')}</span>
          <input bind:this={userField} bind:value={fields.user} class={field} placeholder="root" />
        </label>
        <label class={label}>
          <span>{$tr('hostEditor.port')}</span>
          <input bind:value={fields.port} inputmode="numeric" class={field} placeholder="22" />
        </label>
      </div>

      <div class="space-y-2">
        <label class={label}>
          <span>{$tr('hostEditor.sshKey')}</span>
          <Select
            value={keyModeChosen}
            onchange={(e) => {
              const val = (e.currentTarget as HTMLSelectElement).value;
              if (val === '__custom__') {
                ownKeyChosen = true;
                if ($vaultKeys.some((k) => k.path === fields.identityFile)) {
                  fields.identityFile = '';
                }
              } else {
                ownKeyChosen = false;
                fields.identityFile = val;
              }
            }}
            class={field}
          >
            <option value="">{$tr('hostEditor.noKey')}</option>
            {#each $vaultKeys as k (k.id)}
              <option value={k.path}>{k.name} ({k.keyType})</option>
            {/each}
            <option value="__custom__">{$tr('hostEditor.customKeyPath')}</option>
          </Select>
        </label>

        {#if keyModeChosen === '__custom__'}
          <label class={label}>
            <span>{$tr('hostEditor.identityFilePath')}</span>
            <input
              bind:value={fields.identityFile}
              class="{field} font-mono"
              placeholder={secretNote ?? '~/.ssh/id_ed25519'}
            />
          </label>
        {/if}
      </div>

      <label class={label}>
        <span>{$tr('hostEditor.password')}</span>
        <input
          type="password"
          bind:value={fields.password}
          class={field}
          placeholder={secretNote ?? $tr('hostEditor.passwordHint')}
          autocomplete="off"
        />
      </label>

      <div class="space-y-1.5">
        <span class="block text-xs font-medium text-muted">{$tr('hostEditor.icon')}</span>
        <div class="flex items-center gap-3">
          <div
            class="grid size-12 shrink-0 place-items-center overflow-hidden bg-surface-inset text-xs text-faint"
          >
            {#if fields.icon}
              <img
                src={fields.icon}
                alt={$tr('hostEditor.iconPreview')}
                class="size-full object-contain p-0.5"
                data-testid="icon-preview"
              />
            {:else}
              <span aria-hidden="true">{(fields.name.trim() || '?').slice(0, 2).toUpperCase()}</span>
            {/if}
          </div>
          <input
            bind:this={iconPicker}
            type="file"
            accept={ICON_ACCEPT}
            class="sr-only"
            tabindex="-1"
            aria-label={$tr('hostEditor.icon')}
            onchange={pickIcon}
          />
          <button type="button" class={smallButtonClass} onclick={() => iconPicker?.click()}>
            {fields.icon ? $tr('hostEditor.iconChange') : $tr('hostEditor.iconChoose')}
          </button>
          {#if fields.icon}
            <button type="button" class={smallButtonClass} onclick={() => (fields.icon = '')}>
              {$tr('hostEditor.iconRemove')}
            </button>
          {/if}
        </div>
        <p class="text-xs text-faint">{$tr('hostEditor.iconHint')}</p>
      </div>

      <div class="space-y-1">
        <label class={label}>
          <span>{$tr('hostEditor.tags')}</span>
          <input
            bind:value={fields.tags}
            class={field}
            placeholder="prod, web"
            aria-describedby="host-tags-hint"
          />
        </label>
        <p id="host-tags-hint" class="text-xs text-faint">{$tr('hostEditor.tagsHint')}</p>
      </div>

      <label class={label}>
        <span>{$tr('hostEditor.notes')}</span>
        <textarea
          bind:value={fields.notes}
          rows="2"
          class="{field} resize-y"
          placeholder={$tr('common.optional')}></textarea>
      </label>

      <div class="grid grid-cols-2 gap-3">
        <label class={label}>
          <span>{$tr('hostEditor.monitoring')}</span>
          <Select bind:value={fields.monitoring} class={field}>
            <option value="ssh">{$tr('hostEditor.monitoringSsh')}</option>
            <option value="tcpPort">{$tr('hostEditor.monitoringTcp')}</option>
          </Select>
        </label>
        {#if fields.monitoring === 'tcpPort'}
          <label class={label}>
            <span>Probe port</span>
            <input
              bind:value={fields.monitorPort}
              inputmode="numeric"
              class={field}
              placeholder={fields.port || '22'}
            />
          </label>
        {/if}
      </div>
      {#if fields.monitoring === 'tcpPort'}
        <p class="text-xs text-faint">Checks the port only — no login, and no metrics on the card.</p>
      {/if}

      <div class="flex items-center justify-between gap-4 border-t border-line pt-3.5">
        <div class="min-w-0">
          <p class="text-sm text-fg">Forward SSH agent</p>
          <p class="text-xs text-faint">
            {#if onWindows}
              Not available on Windows yet.
            {:else}
              Terminals here can use your local agent's keys, like <span class="font-mono">ssh -A</span>
              — for sudo or hopping on. Anyone with root on this server can use them while a terminal is open.
            {/if}
          </p>
        </div>
        <button
          type="button"
          role="switch"
          aria-checked={fields.forwardAgent}
          aria-label="Forward SSH agent"
          disabled={onWindows}
          onclick={() => (fields.forwardAgent = !fields.forwardAgent)}
          class="relative h-6 w-11 shrink-0 rounded-sm transition focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus disabled:opacity-50 {fields.forwardAgent
            ? 'bg-accent'
            : 'bg-surface-inset'}"
        >
          <span
            class="absolute top-0.5 h-5 w-5 rounded-sm bg-surface shadow-soft transition-[left] {fields.forwardAgent
              ? 'left-[1.375rem]'
              : 'left-0.5'}"
          ></span>
        </button>
      </div>

      <!-- Port forwarding (`ssh -L`): every row listens on a local port and forwards it to
           a host:port that the server can reach. A single tunnel per host serves all rows. -->
      <div class="space-y-2 border-t border-line pt-3.5">
        <div class="flex items-center justify-between gap-3">
          <span class="text-xs font-medium text-muted">Port forwarding</span>
          <div class="flex gap-2">
            {#if hide && firstLockedRow >= 0}
              <button
                type="button"
                class={smallButtonClass}
                onclick={() => reveal(() => listenFields[firstLockedRow])}
              >
                Reveal
              </button>
            {/if}
            <button
              type="button"
              class={smallButtonClass}
              onclick={() => {
                fields.forwards.push(blankTunnelRow());
                lockedRows.push({ local: false, remote: false });
              }}
            >
              <Icon name="plus" size={12} />
              Add forward
            </button>
          </div>
        </div>
        {#if fields.forwards.length}
          <div class="{tunnelGrid} text-[11px] text-faint">
            <span>Local port</span>
            <span>Remote host</span>
            <span>Port</span>
            <span></span>
          </div>
          {#each fields.forwards as row, i (i)}
            {const listenDisguised = $derived(hide && lockedRows[i].local)}
            {const targetDisguised = $derived(hide && lockedRows[i].remote)}
            <div class={tunnelGrid}>
              <input
                bind:this={listenFields[i]}
                bind:value={
                  () => (listenDisguised ? disguiseListen(row.local) : row.local),
                  (v) => {
                    row.local = v;
                    lockedRows[i].local = false;
                  }
                }
                readonly={listenDisguised}
                class="{field} font-mono {listenDisguised ? disguisedField : ''}"
                placeholder="9443"
                aria-label="Forward {i + 1} local port"
              />
              <input
                bind:value={
                  () => (targetDisguised ? disguiseAddress(row.remoteHost) : row.remoteHost),
                  (v) => {
                    row.remoteHost = v;
                    lockedRows[i].remote = false;
                  }
                }
                readonly={targetDisguised}
                class="{field} font-mono {targetDisguised ? disguisedField : ''}"
                placeholder="localhost"
                aria-label="Forward {i + 1} remote host"
              />
              <input
                bind:value={row.remotePort}
                inputmode="numeric"
                class="{field} font-mono"
                placeholder="9443"
                aria-label="Forward {i + 1} remote port"
              />
              <button
                type="button"
                class="grid h-7 w-7 place-items-center rounded-sm text-muted transition hover:bg-surface-inset hover:text-fg focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus"
                title="Remove forward {i + 1}"
                aria-label="Remove forward {i + 1}"
                onclick={() => {
                  fields.forwards.splice(i, 1);
                  lockedRows.splice(i, 1);
                }}
              >
                <Icon name="close" size={13} />
              </button>
            </div>
          {/each}
          <p class="text-xs text-faint">
            The local port listens on this machine only — write <span class="font-mono">0.0.0.0:8080</span>
            to share it on your network. The remote host is resolved by the server, so
            <span class="font-mono">localhost</span> is the server itself.
          </p>
          <div class="flex items-center justify-between gap-4 pt-1">
            <span class="text-sm text-fg">Start tunnel when Vortyx SSH opens</span>
            <button
              type="button"
              role="switch"
              aria-checked={fields.tunnelAutostart}
              aria-label="Start tunnel when Vortyx SSH opens"
              onclick={() => (fields.tunnelAutostart = !fields.tunnelAutostart)}
              class="relative h-6 w-11 shrink-0 rounded-sm transition focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus {fields.tunnelAutostart
                ? 'bg-accent'
                : 'bg-surface-inset'}"
            >
              <span
                class="absolute top-0.5 h-5 w-5 rounded-sm bg-surface shadow-soft transition-[left] {fields.tunnelAutostart
                  ? 'left-[1.375rem]'
                  : 'left-0.5'}"
              ></span>
            </button>
          </div>
        {:else}
          <p class="text-xs text-faint">
            Reach a service on this server — a database, a web UI — at a port on this machine, like <span
              class="font-mono"
            >
              ssh -L
            </span>.
          </p>
        {/if}
      </div>

      {#if error}
        <p class="text-xs text-status-crit">{$disguiseText(error)}</p>
      {/if}
    </div>

    <footer class="flex justify-end gap-2 border-t border-line px-5 py-3">
      <Button variant="ghost" onclick={onCancel}>{$tr('common.cancel')}</Button>
      <Button variant="primary" type="submit" disabled={submitting}>
        {mode === 'add' ? $tr('dashboard.addHost') : $tr('common.save')}
      </Button>
    </footer>
  </form>
</Modal>
