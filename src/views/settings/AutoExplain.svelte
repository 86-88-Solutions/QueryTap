<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type AutoExplain, type ListenerStatus } from '../../lib/api';

  let listeners = $state<ListenerStatus[]>([]);
  let listener = $state<number>();
  let config = $state<AutoExplain>({
    enabled: false,
    user: '',
    database: '',
    analyze: false,
    buffers: false,
  });
  let hasPassword = $state(false);
  let lockError = $state<string | null>();
  let password = $state('');
  let error = $state('');
  let saved = $state(false);
  let loaded = $state(false);

  onMount(async () => {
    listeners = (await api.listeners()) ?? [];
    if (listeners.length) await choose(listeners[0].id);
  });

  async function choose(id: number) {
    listener = id;
    error = '';
    saved = false;
    password = '';
    const { hasPassword: has, lockError: failed, ...rest } = await api.autoExplain(id);
    config = rest;
    hasPassword = has;
    lockError = failed;
    loaded = true;
  }

  async function save() {
    if (listener === undefined) return;
    error = '';
    saved = false;
    try {
      await api.setAutoExplain(listener, $state.snapshot(config), password || null);
      hasPassword = hasPassword || password !== '';
      password = '';
      saved = true;
    } catch (e) {
      error = String(e);
    }
  }
</script>

<p class="muted intro">
  When a query is flagged slow, QueryTap runs EXPLAIN on it, keeps the plan with the query and
  reports full scans of big tables and row estimates that are far off. It logs in to the database
  with the login below, once per query shape every ten minutes. Statements that write only get the
  estimated plan and never run. The same login finds out which session blocks a query that is still
  waiting for a lock.
</p>

{#if listeners.length === 0}
  <p class="muted">Add a listener first.</p>
{:else}
  <section class="panel">
    <label class="field">
      <span class="label">Listener</span>
      <select value={listener} onchange={(e) => choose(Number(e.currentTarget.value))}>
        {#each listeners as l (l.id)}<option value={l.id}>{l.name}</option>{/each}
      </select>
    </label>
    {#if loaded}
      <label class="check">
        <input type="checkbox" bind:checked={config.enabled} />
        <span><strong>Run EXPLAIN on slow queries</strong></span>
      </label>
      <div class="row">
        <label class="field">
          <span class="label">User</span>
          <input bind:value={config.user} autocomplete="off" />
        </label>
        <label class="field">
          <span class="label">Database</span>
          <input bind:value={config.database} autocomplete="off" />
        </label>
      </div>
      <label class="field">
        <span class="label">Password</span>
        <input
          type="password"
          bind:value={password}
          autocomplete="new-password"
          placeholder={hasPassword ? 'Saved in the OS keychain. Type to replace it.' : ''}
        />
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={config.analyze} />
        <span>
          <strong>Also run EXPLAIN ANALYZE on SELECT statements</strong>
          <span class="muted">
            Adds real timings and row counts, so bad estimates show up. It runs the query a second
            time, in a transaction that is read-only or, on SQL Server, rolled back.
          </span>
        </span>
      </label>
      {#if config.analyze}
        <label class="check">
          <input type="checkbox" bind:checked={config.buffers} />
          <span>
            <strong>Record buffers and I/O timing (PostgreSQL)</strong>
            <span class="muted">
              Adds blocks read from cache and disk to each plan node. I/O timing shows when the
              server has track_io_timing on.
            </span>
          </span>
        </label>
      {/if}
      <div><button onclick={save}>Save</button></div>
    {/if}
  </section>

  {#if lockError}<p class="pill warn">The last lock lookup failed. {lockError}</p>{/if}
  {#if error}<p class="pill err" role="alert">{error}</p>{/if}
  {#if saved}<p role="status" class="muted">Saved.</p>{/if}
{/if}

<style>
  .intro {
    max-width: 720px;
    margin: 0 0 16px;
  }

  section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    max-width: 720px;
    margin-bottom: 16px;
    padding: 16px;
  }

  p {
    margin: 0;
  }

  .row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
</style>
