<script lang="ts">
  import { onMount, type Snippet } from 'svelte';
  import Mark from './lib/Mark.svelte';
  import { storeApi, type StoreStatus } from './lib/store-api';

  let { children }: { children: Snippet } = $props();

  let status = $state<StoreStatus>({ state: 'opening' });
  let confirming = $state(false);
  let error = $state('');

  onMount(() => {
    const unlisten = storeApi.onStatus((s) => (status = s));
    storeApi.status().then((s) => {
      // An event may have arrived first with a newer status.
      if (status.state === 'opening') status = s;
    });
    return () => {
      unlisten.then((stop) => stop()).catch(() => {});
    };
  });

  async function startFresh() {
    error = '';
    try {
      await storeApi.startFresh();
      confirming = false;
      status = { state: 'opening' };
    } catch (e) {
      error = String(e);
    }
  }
</script>

{#if status.state === 'ready'}
  {@render children()}
{:else if status.state === 'opening'}
  <!-- Shows only when opening takes long enough to notice, such as a prune after a long break. -->
  <div class="screen late">
    <p class="muted" role="status">Opening the capture store…</p>
  </div>
{:else if status.state === 'encrypting'}
  <div class="screen">
    <div class="panel" role="dialog" aria-modal="true" aria-labelledby="store-title">
      <div class="brand"><Mark size={22} /><span>QueryTap</span></div>
      <h1 id="store-title">Encrypting your capture store</h1>
      <p>
        QueryTap now keeps captured queries encrypted on disk. This runs once. Your captures stay as
        they are, and listeners start when it finishes.
      </p>
      <div
        class="meter"
        role="progressbar"
        aria-label="Encrypting"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={status.percent}
      >
        <div style:width="{status.percent}%"></div>
      </div>
      <p class="muted">{status.percent}%</p>
    </div>
  </div>
{:else if status.state === 'failed'}
  <div class="screen">
    <div class="panel" role="alertdialog" aria-modal="true" aria-labelledby="store-title">
      <div class="brand"><Mark size={22} /><span>QueryTap</span></div>
      <h1 id="store-title">QueryTap can't open your capture store</h1>
      <p>{status.message}</p>
      {#if status.canStartFresh}
        <p class="muted">
          Start fresh sets the old store aside in the same folder and begins a new, empty one. If
          the key turns up again, the old store can still be read.
        </p>
        <div class="actions">
          {#if confirming}
            <button class="danger" onclick={startFresh}>Start with an empty store</button>
            <button onclick={() => (confirming = false)}>Cancel</button>
          {:else}
            <button onclick={() => (confirming = true)}>Start fresh…</button>
          {/if}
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

  .late {
    opacity: 0;
    animation: appear 0.2s 0.6s forwards;
  }

  @keyframes appear {
    to {
      opacity: 1;
    }
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 12px;
    width: min(520px, 100%);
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

  .meter {
    height: 8px;
    border: 1px solid var(--rule);
    background: var(--side);
  }

  .meter div {
    height: 100%;
    background: var(--phosphor);
  }

  .actions {
    display: flex;
    gap: 8px;
  }

  .error {
    color: var(--red);
  }
</style>
