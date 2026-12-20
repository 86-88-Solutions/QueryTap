<script lang="ts">
  import { onDestroy, onMount, type Snippet } from 'svelte';
  import Mark from './lib/Mark.svelte';
  import { lockApi, type LockStatus } from './lib/lock-api';

  let { children }: { children: Snippet } = $props();

  /** How often use of the window restarts the idle timer, at most. */
  const ACTIVITY_EVERY_MS = 20_000;

  let status = $state<LockStatus>();
  let passphrase = $state('');
  let error = $state('');
  let busy = $state(false);
  let forgot = $state(false);
  let wipeText = $state('');
  let now = $state(Date.now());
  let retryAt = $state(0);
  let lastActivity = 0;

  const waitSeconds = $derived(Math.max(0, Math.ceil((retryAt - now) / 1000)));

  async function refresh() {
    try {
      status = await lockApi.status();
      now = Date.now();
      retryAt = now + status.retryInMs;
    } catch (e) {
      error = String(e);
    }
  }

  const tick = setInterval(() => (now = Date.now()), 1000);
  onDestroy(() => clearInterval(tick));

  onMount(() => {
    const unlisten = lockApi.onChange(refresh);
    refresh();
    const active = () => {
      if (!status || status.locked) return;
      const t = Date.now();
      if (t - lastActivity < ACTIVITY_EVERY_MS) return;
      lastActivity = t;
      lockApi.activity().catch(() => {});
    };
    window.addEventListener('pointerdown', active, true);
    window.addEventListener('keydown', active, true);
    return () => {
      window.removeEventListener('pointerdown', active, true);
      window.removeEventListener('keydown', active, true);
      unlisten.then((stop) => stop()).catch(() => {});
    };
  });

  async function attempt(run: () => Promise<void>) {
    busy = true;
    error = '';
    try {
      await run();
      passphrase = '';
      forgot = false;
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
    await refresh();
  }

  function unlock(event: SubmitEvent) {
    event.preventDefault();
    if (!passphrase) return;
    attempt(() => lockApi.unlock(passphrase));
  }
</script>

{#if status && !status.locked}
  {@render children()}
{:else if status}
  <div class="screen">
    <div class="panel" role="dialog" aria-modal="true" aria-labelledby="lock-title">
      <div class="brand"><Mark size={22} /><span>QueryTap</span></div>
      <h1 id="lock-title">QueryTap is locked</h1>
      <p class="muted">Listeners keep capturing while the app is locked.</p>
      {#if !forgot}
        <form onsubmit={unlock}>
          <label>
            Passphrase
            <!-- svelte-ignore a11y_autofocus -->
            <input
              type="password"
              autocomplete="current-password"
              autofocus
              bind:value={passphrase}
              disabled={busy || waitSeconds > 0}
            />
          </label>
          <div class="actions">
            <button type="submit" class="primary" disabled={busy || waitSeconds > 0 || !passphrase}>
              Unlock
            </button>
            {#if status.osAuth}
              <button type="button" disabled={busy} onclick={() => attempt(lockApi.unlockWithOs)}>
                Unlock with {status.osAuth}
              </button>
            {/if}
          </div>
        </form>
        {#if waitSeconds > 0}
          <p role="status" class="muted">Too many wrong tries. Try again in {waitSeconds} s.</p>
        {/if}
        <button class="link" onclick={() => ((forgot = true), (error = ''))}>
          Forgot your passphrase?
        </button>
      {:else if status.resetWith}
        <p>
          Confirm it's you with {status.resetWith} to turn the app lock off. Your captures and settings
          stay. Set a new passphrase in Settings afterwards.
        </p>
        <div class="actions">
          <button disabled={busy} onclick={() => attempt(lockApi.resetWithOs)}>
            Turn the lock off with {status.resetWith}
          </button>
          <button onclick={() => (forgot = false)}>Back</button>
        </div>
      {:else}
        <p>
          Without the passphrase, the only way back in is to wipe all data: captures, listeners,
          settings and the audit log. QueryTap then restarts empty and unlocked.
        </p>
        <label>
          <span>Type <code>wipe</code> to confirm</span>
          <input bind:value={wipeText} autocomplete="off" />
        </label>
        <div class="actions">
          <button
            class="danger"
            disabled={busy || wipeText.trim().toLowerCase() !== 'wipe'}
            onclick={() => attempt(lockApi.wipe)}
          >
            Wipe all data
          </button>
          <button onclick={() => (forgot = false)}>Back</button>
        </div>
      {/if}
      {#if error}<p role="alert" class="error">{error}</p>{/if}
    </div>
  </div>
{/if}

<style>
  .screen {
    display: grid;
    place-items: center;
    height: 100%;
    padding: 24px;
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 12px;
    width: min(440px, 100%);
    padding: 24px;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    font: 700 15px var(--font-display);
    letter-spacing: 0.16em;
    text-transform: uppercase;
  }

  h1 {
    margin: 0;
    font-size: 18px;
  }

  p {
    margin: 0;
  }

  form,
  label {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .link {
    align-self: flex-start;
    padding: 0;
    border: none;
    background: none;
    color: var(--phosphor);
    text-decoration: underline;
  }

  .error {
    color: var(--red);
  }
</style>
