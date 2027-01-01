<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type IndexAdvice, type IndexReport, type ListenerStatus } from '../lib/api';
  import { formatCount, formatDuration } from '../lib/format';
  import { openSettings } from '../lib/nav.svelte';
  import AskAiButton from './AskAiButton.svelte';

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
  const cost = (n: number) => n.toLocaleString(undefined, { maximumFractionDigits: 0 });
  const change = (before: number, after: number) =>
    before ? `${Math.round(((after - before) / before) * 100)}%` : '–';
  /** The existing index lacks only the included columns. */
  const sameKey = (a: IndexAdvice) =>
    a.columns.every((c, i) => c.toLowerCase() === a.overlapping?.columns[i]?.toLowerCase());
  const shapeCost = (a: IndexAdvice, fingerprint: string) =>
    a.whatIf?.shapes.find((s) => s.fingerprint === fingerprint);
</script>

<header>
  <div>
    <h1>Indexes</h1>
    <p class="muted">
      Indexes that would help the full scans and key lookups in kept plans, by table. QueryTap shows
      the SQL and never creates an index.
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
    {#if report.whatIf === 'unavailable'}
      <p class="muted" role="note">
        Install the HypoPG extension in this database to see the planner's cost with each index
        before you create it: <code>CREATE EXTENSION hypopg;</code>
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
              {#if listener !== undefined}
                <AskAiButton
                  label="Ask AI about this index"
                  request={{
                    topic: {
                      kind: 'index',
                      listener,
                      schema: a.schema,
                      table: a.table,
                      columns: a.columns,
                    },
                  }}
                />
              {/if}
            </div>
            <p class="muted">
              Helps {a.shapes.length}
              {a.shapes.length === 1 ? 'query shape' : 'query shapes'} that took
              {formatDuration(a.totalUs)} over {formatCount(calls(a))} calls.
            </p>
            {#if a.whatIf}
              <p class="whatif">
                Planner cost with this index: {cost(a.whatIf.before)} → {cost(a.whatIf.after)}
                ({change(a.whatIf.before, a.whatIf.after)}), checked with a HypoPG hypothetical
                index.
              </p>
            {/if}
            {#if a.overlapping}
              <p class="muted">
                The existing index <span class="mono">{a.overlapping.name}</span>
                ({a.overlapping.columns.join(', ')})
                {#if sameKey(a)}
                  finds the same rows. Add the included columns to that index instead.
                {:else}
                  starts with the same column but does not cover the others.
                {/if}
              </p>
            {/if}
            <ul class="shapes">
              {#each a.shapes as s (s.fingerprint)}
                {const c = $derived(shapeCost(a, s.fingerprint))}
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
                  {#if c?.error}
                    <span class="muted" title={c.error}>could not plan</span>
                  {:else if c && c.before !== null && c.after !== null}
                    <span class="muted">
                      cost {cost(c.before)} → {cost(c.after)}{c.usesIndex
                        ? ''
                        : ', plan does not use the index'}
                    </span>
                  {/if}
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

  .panel {
    padding: 16px;
  }

  .panel h2 {
    margin-bottom: 12px;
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

  .whatif {
    margin: 4px 0;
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
