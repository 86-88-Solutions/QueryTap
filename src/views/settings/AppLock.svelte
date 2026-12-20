<script lang="ts">
  import { onMount } from 'svelte';
  import { lockApi, type LockOptions, type LockSettings } from '../../lib/lock-api';

  const IDLE_CHOICES = [
    { minutes: 5, label: '5 minutes' },
    { minutes: 15, label: '15 minutes' },
    { minutes: 30, label: '30 minutes' },
    { minutes: 60, label: '1 hour' },
    { minutes: 0, label: 'Never' },
  ];
  const MIN_LENGTH = 8;

  let settings = $state<LockSettings>();
  let passphrase = $state('');
  let confirm = $state('');
  let current = $state('');
  let changing = $state(false);
  let turningOff = $state(false);
  let error = $state('');
  let saved = $state('');
  let busy = $state(false);

  onMount(async () => (settings = await lockApi.settings()));

  const options = $derived<LockOptions | undefined>(
    settings && {
      osAuth: settings.osAuth,
      idleMinutes: settings.idleMinutes,
      lockOnSleep: settings.lockOnSleep,
    },
  );
  const mismatch = $derived(confirm !== '' && confirm !== passphrase);
  const short = $derived(passphrase !== '' && passphrase.length < MIN_LENGTH);
  const ready = $derived(passphrase.length >= MIN_LENGTH && passphrase === confirm);

  function reset() {
    passphrase = '';
    confirm = '';
    current = '';
    changing = false;
    turningOff = false;
  }

  async function run(action: () => Promise<void>, done: string) {
    busy = true;
    error = '';
    saved = '';
    try {
      await action();
      reset();
      settings = await lockApi.settings();
      saved = done;
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  async function setOption(change: Partial<LockOptions>) {
    if (!settings || !options) return;
    const next = { ...options, ...change };
    settings = { ...settings, ...next };
    if (settings.enabled) await run(() => lockApi.setOptions(next), 'Saved.');
  }
</script>

{#if settings && options}
  <section class="panel">
    <h2>App lock</h2>
    <p class="muted">
      Hides QueryTap behind a lock screen when it starts, after you leave it idle and when this
      computer sleeps or its screen locks. Listeners and the local MCP server keep running while
      it's locked.
    </p>

    <label class="row">
      Lock after
      <select
        value={settings.idleMinutes}
        onchange={(e) => setOption({ idleMinutes: Number(e.currentTarget.value) })}
      >
        {#each IDLE_CHOICES as choice (choice.minutes)}
          <option value={choice.minutes}>{choice.label}</option>
        {/each}
      </select>
      idle
    </label>
    <label class="row">
      <input
        type="checkbox"
        checked={settings.lockOnSleep}
        onchange={(e) => setOption({ lockOnSleep: e.currentTarget.checked })}
      />
      Lock when the computer sleeps or the screen locks
    </label>
    {#if settings.osAuthName}
      <label class="row">
        <input
          type="checkbox"
          checked={settings.osAuth}
          onchange={(e) => setOption({ osAuth: e.currentTarget.checked })}
        />
        Unlock with {settings.osAuthName}
      </label>
    {/if}

    {#if !settings.enabled}
      <p>
        Choose a passphrase of at least {MIN_LENGTH} characters. It always unlocks QueryTap{settings.osAuthName
          ? `, even with ${settings.osAuthName} on`
          : ''}.
      </p>
      {@render newPassphrase()}
      <div class="row">
        <button
          class="primary"
          disabled={busy || !ready}
          onclick={() => run(() => lockApi.enable(passphrase, options), 'The app lock is on.')}
        >
          Turn on app lock
        </button>
      </div>
    {:else}
      <div class="row">
        <button disabled={busy} onclick={() => lockApi.lockNow()}>Lock now</button>
        {#if !changing && !turningOff}
          <button onclick={() => ((changing = true), (saved = ''))}>Change passphrase…</button>
          <button class="danger" onclick={() => ((turningOff = true), (saved = ''))}>
            Turn off…
          </button>
        {/if}
      </div>
      {#if changing || turningOff}
        <label class="field">
          Current passphrase
          <input type="password" autocomplete="current-password" bind:value={current} />
        </label>
      {/if}
      {#if changing}
        {@render newPassphrase()}
        <div class="row">
          <button
            class="primary"
            disabled={busy || !ready || !current}
            onclick={() =>
              run(() => lockApi.changePassphrase(current, passphrase), 'Passphrase changed.')}
          >
            Change passphrase
          </button>
          <button onclick={reset}>Cancel</button>
        </div>
      {:else if turningOff}
        <div class="row">
          <button
            class="danger"
            disabled={busy || !current}
            onclick={() => run(() => lockApi.disable(current), 'The app lock is off.')}
          >
            Turn off app lock
          </button>
          <button onclick={reset}>Cancel</button>
        </div>
      {/if}
    {/if}
    {#if error}<p role="alert" class="error">{error}</p>{/if}
    {#if saved}<p role="status" class="muted">{saved}</p>{/if}
  </section>
{/if}

{#snippet newPassphrase()}
  <label class="field">
    New passphrase
    <input type="password" autocomplete="new-password" bind:value={passphrase} />
  </label>
  <label class="field">
    Repeat it
    <input type="password" autocomplete="new-password" bind:value={confirm} />
  </label>
  {#if short}
    <p class="error">Use at least {MIN_LENGTH} characters.</p>
  {:else if mismatch}
    <p class="error">The two passphrases differ.</p>
  {/if}
{/snippet}

<style>
  section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    max-width: 720px;
    padding: 16px;
  }

  p,
  h2 {
    margin: 0;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-width: 360px;
  }

  .error {
    color: var(--red);
  }
</style>
