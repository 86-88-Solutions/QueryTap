<script lang="ts">
  import { listen } from '@tauri-apps/api/event';
  import { onDestroy, onMount } from 'svelte';
  import {
    api,
    type ListenerStatus,
    type QueryRecord,
    type QueryStats,
    type StatsChange,
    type StatsFilter,
    type TagStats,
    type Trends,
    can,
  } from '../lib/api';
  import { formatCount, formatDuration, formatTime } from '../lib/format';
  import Sparkline from '../lib/Sparkline.svelte';
  import ExplainDialog from './ExplainDialog.svelte';
  import TrendChart from './TrendChart.svelte';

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
  const HOUR = 60 * 60_000;
  const DAY = 24 * HOUR;
  const ranges = [
    { label: 'All time', ms: undefined },
    { label: 'Last 15 minutes', ms: 15 * 60_000 },
    { label: 'Last hour', ms: HOUR },
    { label: 'Last 24 hours', ms: DAY },
    { label: 'Last 7 days', ms: 7 * DAY },
  ];
  const baselines = [
    { label: 'Previous period', value: 'previous' },
    { label: 'Same time a day before', value: 'day' },
    { label: 'Same time a week before', value: 'week' },
    { label: 'Before and after a time', value: 'split' },
  ] as const;
  type Baseline = (typeof baselines)[number]['value'];

  let stats = $state<QueryStats[]>([]);
  let trends = $state<Trends>();
  let changes = $state<StatsChange[]>([]);
  let tagged = $state<TagStats[]>([]);
  let tagKeys = $state<string[]>([]);
  let listeners = $state<ListenerStatus[]>([]);
  let listener = $state<number>();
  let range = $state<number>();
  let groupBy = $state('');
  let comparing = $state(false);
  let baseline = $state<Baseline>('previous');
  let splitAt = $state(localInput(Date.now() - HOUR));
  let sort = $state<Column>('totalUs');
  let descending = $state(true);
  let open = $state<string>();
  let explaining = $state<QueryRecord>();
  let loaded = $state(false);

  const sorted = $derived(
    [...stats].sort((a, b) => (descending ? b[sort] - a[sort] : a[sort] - b[sort])),
  );
  const trendOf = $derived(new Map(trends?.shapes.map((s) => [s.fingerprint, s.points]) ?? []));
  const name = (id: number) => listeners.find((l) => l.id === id)?.name ?? `Listener ${id}`;
  const mode = $derived(comparing ? 'compare' : groupBy ? 'tag' : 'shapes');

  function localInput(ms: number) {
    const d = new Date(ms - new Date(ms).getTimezoneOffset() * 60_000);
    return d.toISOString().slice(0, 16);
  }

  /** The two ranges to compare: the chosen range against the baseline before it. */
  function compareRanges(now: number): [StatsFilter, StatsFilter] {
    const length = range ?? DAY;
    if (baseline === 'split') {
      const at = new Date(splitAt).getTime();
      return [
        { listener, fromMs: at - length, toMs: at - 1 },
        { listener, fromMs: at, toMs: Math.min(now, at + length - 1) },
      ];
    }
    const shift = baseline === 'day' ? DAY : baseline === 'week' ? 7 * DAY : length;
    return [
      { listener, fromMs: now - length - shift, toMs: now - shift },
      { listener, fromMs: now - length, toMs: now },
    ];
  }

  const refresh = async () => {
    const now = Date.now();
    const fromMs = range === undefined ? undefined : now - range;
    if (comparing) {
      const [before, after] = compareRanges(now);
      changes = await api.compareStats(before, after);
    } else if (groupBy) {
      tagged = await api.tagStats({ listener, fromMs }, groupBy);
    } else {
      [stats, trends] = await Promise.all([
        api.queryStats({ listener, fromMs }),
        api.queryTrends({ listener, fromMs, points: 24 }),
      ]);
    }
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

  /** A larger trend for one shape, with more buckets than the list. */
  let detail = $state<Trends>();
  async function toggle(fingerprint: string) {
    open = open === fingerprint ? undefined : fingerprint;
    detail = undefined;
    if (open) {
      detail = await api.queryTrends({
        listener,
        fromMs: range === undefined ? undefined : Date.now() - range,
        fingerprints: [fingerprint],
        points: 96,
      });
    }
  }

  const percent = (before: number, after: number) => {
    if (before === 0) return '';
    const change = Math.round(((after - before) / before) * 100);
    return change === 0 ? '0%' : `${change > 0 ? '+' : ''}${change}%`;
  };
  const signed = (us: number) =>
    `${us > 0 ? '+' : us < 0 ? '−' : ''}${formatDuration(Math.abs(us))}`;

  let stale = false;
  const timer = setInterval(() => {
    if (stale && !comparing) {
      stale = false;
      void refresh();
    }
  }, 2000);
  let unlisten: (() => void) | undefined;
  onMount(async () => {
    unlisten = await listen('queries', () => (stale = true));
    listeners = await api.listeners();
    tagKeys = await api.tagKeys();
  });
  onDestroy(() => {
    clearInterval(timer);
    unlisten?.();
  });
  $effect(() => {
    void [listener, range, groupBy, comparing, baseline, splitAt];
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
        {#if !(comparing && r.ms === undefined)}
          <option value={r.ms}>{r.label}</option>
        {/if}
      {/each}
    </select>
    <select aria-label="Group by" bind:value={groupBy} disabled={comparing}>
      <option value="">By query shape</option>
      {#each tagKeys as key (key)}
        <option value={key}>By tag: {key}</option>
      {/each}
    </select>
    <button
      aria-pressed={comparing}
      onclick={() => {
        comparing = !comparing;
        if (comparing && range === undefined) range = DAY;
      }}
    >
      Compare
    </button>
  </div>
</header>

{#if comparing}
  <div class="compare">
    <label>
      <span class="label">Compare with</span>
      <select aria-label="Compare with" bind:value={baseline}>
        {#each baselines as b (b.value)}
          <option value={b.value}>{b.label}</option>
        {/each}
      </select>
    </label>
    {#if baseline === 'split'}
      <label>
        <span class="label">Split at</span>
        <input type="datetime-local" aria-label="Split at" bind:value={splitAt} />
      </label>
    {/if}
    <p class="muted">
      Shapes sorted by the extra time they took in the later range. New shapes count all their time.
    </p>
  </div>
{/if}

<div class="body">
  {#if mode === 'compare'}
    {#if loaded && changes.length === 0}
      <section class="panel empty">
        <h2>No queries</h2>
        <p class="muted">Neither range has queries from your listeners.</p>
      </section>
    {:else}
      <div class="panel">
        <table>
          <thead>
            <tr>
              <th>Query shape</th>
              <th class="num">Calls</th>
              <th class="num">Mean</th>
              <th class="num">p95</th>
              <th class="num">Total</th>
              <th class="num">Extra time</th>
              <th><span class="sr-only">Actions</span></th>
            </tr>
          </thead>
          <tbody>
            {#each changes as c (c.fingerprint)}
              {const b = $derived(c.before)}
              {const a = $derived(c.after)}
              <tr>
                <td class="mono">
                  <div class="shape">{c.fingerprint}</div>
                  {#if !b}<span class="pill">New</span>{:else if !a}<span class="pill">
                      Gone
                    </span>{/if}
                </td>
                <td class="mono num">
                  {formatCount(b?.calls ?? 0)} → {formatCount(a?.calls ?? 0)}
                  <div class="muted">{b && a ? percent(b.calls, a.calls) : ''}</div>
                </td>
                <td class="mono num">
                  {b ? formatDuration(b.meanUs) : '–'} → {a ? formatDuration(a.meanUs) : '–'}
                  <div class="muted">{b && a ? percent(b.meanUs, a.meanUs) : ''}</div>
                </td>
                <td class="mono num">
                  {b ? formatDuration(b.p95Us) : '–'} → {a ? formatDuration(a.p95Us) : '–'}
                  <div class={['muted', { worse: b && a && a.p95Us > b.p95Us * 1.2 }]}>
                    {b && a ? percent(b.p95Us, a.p95Us) : ''}
                  </div>
                </td>
                <td class="mono num">
                  {formatDuration(b?.totalUs ?? 0)} → {formatDuration(a?.totalUs ?? 0)}
                </td>
                <td class={['mono num', { worse: c.extraUs > 0 }]}>{signed(c.extraUs)}</td>
                <td class="actions">
                  <button class="small" onclick={() => onshow(c.fingerprint, listener)}>
                    Show queries
                  </button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {:else if mode === 'tag'}
    {#if loaded && tagged.length === 0}
      <section class="panel empty">
        <h2>No tagged queries</h2>
        <p class="muted">No query in this range carries the {groupBy} tag.</p>
      </section>
    {:else}
      <div class="panel">
        <table>
          <thead>
            <tr>
              <th>{groupBy}</th>
              <th class="num">Calls</th>
              <th class="num">Total</th>
              <th class="num">Mean</th>
              <th class="num">p95</th>
              <th class="num">Errors</th>
              <th class="num">Shapes</th>
              <th class="num">Last seen</th>
            </tr>
          </thead>
          <tbody>
            {#each tagged as t (t.value)}
              <tr>
                <td class="mono"><div class="shape">{t.value}</div></td>
                <td class="mono num">{formatCount(t.calls)}</td>
                <td class="mono num">{formatDuration(t.totalUs)}</td>
                <td class="mono num">{formatDuration(t.meanUs)}</td>
                <td class="mono num">{formatDuration(t.p95Us)}</td>
                <td class="mono num">
                  {#if t.errors > 0}<span class="pill err">
                      {formatCount(t.errors)}
                    </span>{:else}0{/if}
                </td>
                <td class="mono num">{formatCount(t.shapes)}</td>
                <td class="mono muted num">{formatTime(t.lastSeenMs)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      <p class="muted">Tags come from the stored queries, so older ranges follow retention.</p>
    {/if}
  {:else if loaded && sorted.length === 0}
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
            <th>Trend</th>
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
              <td class="mono">
                <button
                  class="shape-toggle"
                  aria-expanded={open === s.fingerprint}
                  onclick={() => toggle(s.fingerprint)}
                >
                  <div class="shape">{s.fingerprint}</div>
                </button>
              </td>
              <td>
                {#if trendOf.get(s.fingerprint)}
                  <Sparkline points={trendOf.get(s.fingerprint) ?? []} />
                {/if}
              </td>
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
            {#if open === s.fingerprint}
              <tr class="detail">
                <td colspan={columns.length + 3}>
                  {#if detail?.shapes[0]}
                    <TrendChart
                      points={detail.shapes[0].points}
                      fromMs={detail.fromMs}
                      bucketMs={detail.bucketMs}
                    />
                  {:else if detail}
                    <p class="muted">No calls in this range.</p>
                  {/if}
                </td>
              </tr>
            {/if}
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

  .compare {
    display: flex;
    align-items: flex-end;
    gap: 16px;
    padding: 12px 24px;
    border-bottom: 1px solid var(--rule);
  }

  .compare label {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .compare p {
    margin: 0 0 6px;
  }

  .shape-toggle {
    display: block;
    height: auto;
    padding: 0;
    white-space: normal;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .detail td {
    padding: 12px 16px 16px;
  }

  .worse {
    color: var(--red);
  }
</style>
