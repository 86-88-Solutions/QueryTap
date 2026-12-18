<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type IndexAdvice, type IndexReport, type ListenerStatus } from '../lib/api';
  import { formatCount, formatDuration } from '../lib/format';
  import { openSettings } from '../lib/nav.svelte';

  let { onshow }: { onshow: (fingerprint: string, listener: number) => void } = $props();

  let listeners = $state<ListenerStatus[]>([]);
  let listener = $state<number>();
  let report = $state<IndexReport>();
  let error = $state('');
  let loading = $state(false);
  let copied = $state('');

  const tables = $derived.by(() => {
    const out: Record<string, IndexAdvice[]> = {};
    for (const a of report?.suggestions ?? []) {
      const name = a.schema ? `${a.schema}.${a.table}` : a.table;
      (out[name] ??= []).push(a);
    }
    return Object.entries(out);
  });

  async function load() {
    if (listener === undefined) return;
    loading = true;
    error = '';
    try {
      report = await api.indexSuggestions(listener);
    } catch (e) {
      error = String(e);
      report = undefined;
    } finally {
      loading = false;
    }
  }

  async function copy(sql: string) {
    await navigator.clipboard.writeText(sql);
    copied = sql;
  }

  onMount(async () => {
    listeners = await api.listeners();
    listener = listeners[0]?.id;
    await load();
  });

  const calls = (a: IndexAdvice) => a.shapes.reduce((n, s) => n + s.calls, 0);
</script>

<header>
  <div>
    <h1>Indexes</h1>
    <p class="muted">
      Indexes that would help the full scans in kept plans, by table. QueryTap shows the SQL and
      never creates an index.
    </p>
  </div>
  <div class="filters">
    <select bind:value={listener} onchange={load} aria-label="Listener">
      {#each listeners as l (l.id)}
        <option value={l.id}>{l.name}</option>
      {/each}
    </select>
    <button class="small" onclick={load} disabled={loading}>Reload</button>
  </div>
</header>

<div class="body">
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if report}
    {#if report.checked}
      <p class="muted" role="status">
        Checked against the existing indexes with the auto-EXPLAIN login.
        {#if report.covered.length}
          {report.covered.length} suggestions are hidden because an index already covers them.
        {/if}
      </p>
    {:else}
      <p class="muted" role="status">
        {#if report.checkError}
          Could not read the existing indexes: {report.checkError}
        {:else}
          Existing indexes were not checked. Turn on auto-EXPLAIN with a login to check them.
        {/if}
        <button class="link small" onclick={() => openSettings('autoexplain')}>
          Auto-EXPLAIN settings
        </button>
      </p>
    {/if}
    {#if tables.length === 0}
      <section class="panel empty">
        <h2>No suggestions</h2>
        <p class="muted">
          No kept plan has a full scan an index would help. Plans come from Explain and from
          auto-EXPLAIN.
        </p>
      </section>
    {/if}
    {#each tables as [table, advice] (table)}
      <section class="panel" aria-label="Table {table}">
        <h2 class="mono">{table}</h2>
        {#each advice as a (a.sql)}
          <div class="advice">
            <div class="sql">
              <code>{a.sql}</code>
              <button class="small" onclick={() => copy(a.sql)}>
                {copied === a.sql ? 'Copied' : 'Copy'}
              </button>
            </div>
            <p class="muted">
              Helps {a.shapes.length}
              {a.shapes.length === 1 ? 'query shape' : 'query shapes'} that took
              {formatDuration(a.totalUs)} over {formatCount(calls(a))} calls.
            </p>
            {#if a.overlapping}
              <p class="muted">
                The existing index <span class="mono">{a.overlapping.name}</span>
                ({a.overlapping.columns.join(', ')}) starts with the same column but does not cover
                the others.
              </p>
            {/if}
            <ul class="shapes">
              {#each a.shapes as s (s.fingerprint)}
                <li>
                  <button
                    class="link mono"
                    title={s.fingerprint}
                    onclick={() => onshow(s.fingerprint, listener!)}
                  >
                    {s.fingerprint}
                  </button>
                  <span class="muted">
                    {formatCount(s.calls)} calls, {formatDuration(s.totalUs)}
                  </span>
                </li>
              {/each}
            </ul>
          </div>
        {/each}
      </section>
    {/each}
  {/if}
</div>

<style>
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 16px 24px;
    border-bottom: 1px solid var(--rule);
  }

  header p {
    margin: 4px 0 0;
  }

  .filters {
    display: flex;
    gap: 8px;
  }

  .body {
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 16px 24px;
    overflow: auto;
  }

  .advice + .advice {
    margin-top: 16px;
    padding-top: 16px;
    border-top: 1px solid var(--rule);
  }

  .sql {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .shapes {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .shapes li {
    display: flex;
    gap: 12px;
    padding: 2px 0;
  }

  .link {
    height: auto;
    padding: 0;
    border: 0;
    background: none;
    color: var(--phosphor);
    font-weight: 400;
    text-decoration: underline;
    max-width: 640px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .error {
    color: var(--red);
  }
</style>
