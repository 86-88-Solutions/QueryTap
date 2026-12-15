<script lang="ts">
  import { listen } from '@tauri-apps/api/event';
  import { onDestroy, onMount } from 'svelte';
  import { api, type ListenerStatus, type QueryRecord, type QueryStats, can } from '../lib/api';
  import { formatCount, formatDuration, formatTime } from '../lib/format';
  import ExplainDialog from './ExplainDialog.svelte';

  let { onshow }: { onshow: (fingerprint: string, listener: number | undefined) => void } =
    $props();

  type Column = 'totalUs' | 'calls' | 'meanUs' | 'p95Us' | 'rows' | 'errors' | 'lastSeenMs';
  const columns: { key: Column; label: string }[] = [
    { key: 'calls', label: 'Calls' },
    { key: 'totalUs', label: 'Total' },
    { key: 'meanUs', label: 'Mean' },
    { key: 'p95Us', label: 'p95' },
    { key: 'rows', label: 'Rows' },
    { key: 'errors', label: 'Errors' },
    { key: 'lastSeenMs', label: 'Last seen' },
  ];
  const ranges = [
    { label: 'All time', ms: undefined },
    { label: 'Last 15 minutes', ms: 15 * 60_000 },
    { label: 'Last hour', ms: 60 * 60_000 },
    { label: 'Last 24 hours', ms: 24 * 60 * 60_000 },
  ];

  let stats = $state<QueryStats[]>([]);
  let listeners = $state<ListenerStatus[]>([]);
  let listener = $state<number>();
  let range = $state<number>();
  let sort = $state<Column>('totalUs');
  let descending = $state(true);
  let explaining = $state<QueryRecord>();
  let loaded = $state(false);

  const sorted = $derived(
    [...stats].sort((a, b) => (descending ? b[sort] - a[sort] : a[sort] - b[sort])),
  );
  const name = (id: number) => listeners.find((l) => l.id === id)?.name ?? `Listener ${id}`;

  const refresh = async () => {
    stats = await api.queryStats({
      listener,
      fromMs: range === undefined ? undefined : Date.now() - range,
    });
    loaded = true;
  };

  function sortBy(column: Column) {
    descending = sort === column ? !descending : true;
    sort = column;
  }

  async function explain(fingerprint: string) {
    const [latest] = await api.queries({ fingerprint, listener, limit: 1 });
    explaining = latest;
  }

  let stale = false;
  const timer = setInterval(() => {
    if (stale) {
      stale = false;
      void refresh();
    }
  }, 2000);
  let unlisten: (() => void) | undefined;
  onMount(async () => {
    unlisten = await listen('queries', () => (stale = true));
    listeners = await api.listeners();
  });
  onDestroy(() => {
    clearInterval(timer);
    unlisten?.();
  });
  $effect(() => {
    void [listener, range];
    void refresh();
  });
</script>

<header>
  <div>
    <h1>Query groups</h1>
    <p class="muted">Every query shape with how often it ran and what it cost.</p>
  </div>
  <div class="filters">
    <select aria-label="Listener" bind:value={listener}>
      <option value={undefined}>All listeners</option>
      {#each listeners as l (l.id)}
        <option value={l.id}>{l.name}</option>
      {/each}
    </select>
    <select aria-label="Time range" bind:value={range}>
      {#each ranges as r (r.label)}
        <option value={r.ms}>{r.label}</option>
      {/each}
    </select>
  </div>
</header>

<div class="body">
  {#if loaded && sorted.length === 0}
    <section class="panel empty">
      <h2>No queries</h2>
      <p class="muted">Nothing in this range has gone through your listeners.</p>
    </section>
  {:else}
    <div class="panel">
      <table>
        <thead>
          <tr>
            <th>Query shape</th>
            {#each columns as c (c.key)}
              <th
                class="num"
                aria-sort={sort === c.key ? (descending ? 'descending' : 'ascending') : 'none'}
              >
                <button class="sort" onclick={() => sortBy(c.key)}>
                  {c.label}{sort === c.key ? (descending ? ' ▼' : ' ▲') : ''}
                </button>
              </th>
            {/each}
            <th><span class="sr-only">Actions</span></th>
          </tr>
        </thead>
        <tbody>
          {#each sorted as s (s.fingerprint)}
            <tr>
              <td class="mono"><div class="shape">{s.fingerprint}</div></td>
              <td class="mono num">{formatCount(s.calls)}</td>
              <td class="mono num">{formatDuration(s.totalUs)}</td>
              <td class="mono num">{formatDuration(s.meanUs)}</td>
              <td class="mono num">{formatDuration(s.p95Us)}</td>
              <td class="mono num">{formatCount(s.rows)}</td>
              <td class="mono num">
                {#if s.errors > 0}<span class="pill err">{formatCount(s.errors)}</span>{:else}0{/if}
              </td>
              <td class="mono muted num">{formatTime(s.lastSeenMs)}</td>
              <td class="actions">
                <button class="small" onclick={() => onshow(s.fingerprint, listener)}>
                  Show queries
                </button>
                <button
                  class="small"
                  disabled={!can('operator')}
                  onclick={() => explain(s.fingerprint)}
                >
                  Explain
                </button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>

{#if explaining}
  <ExplainDialog
    query={explaining}
    listenerName={name(explaining.listener)}
    onclose={() => (explaining = undefined)}
  />
{/if}

<style>
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 16px 24px;
    border-bottom: 1px solid var(--rule);
  }

  p {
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
    padding: 24px;
  }

  .sort {
    height: auto;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    text-transform: inherit;
    letter-spacing: inherit;
  }

  .shape {
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    word-break: break-word;
  }

  .num {
    text-align: right;
    white-space: nowrap;
  }

  .actions {
    display: flex;
    gap: 8px;
    white-space: nowrap;
  }

  .empty {
    padding: 24px;
  }
</style>
