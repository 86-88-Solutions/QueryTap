<script lang="ts">
  import { listen } from '@tauri-apps/api/event';
  import { onDestroy, onMount } from 'svelte';
  import {
    api,
    can,
    type DeleteScope,
    type ListenerStatus,
    type QueryFilter,
    type QueryRecord,
    type ReplayFrom,
    type Rule,
  } from '../lib/api';
  import { matches } from '../lib/filter';
  import { formatCount, formatDuration, formatTime } from '../lib/format';
  import { ruleLabel, ruleTitle } from '../lib/rules';
  import VirtualList from '../lib/VirtualList.svelte';
  import ExportDialog from './ExportDialog.svelte';
  import DeleteDialog from './DeleteDialog.svelte';
  import ExplainDialog from './ExplainDialog.svelte';
  import QueryDetail from './QueryDetail.svelte';

  let { initial = {}, onreplay }: { initial?: QueryFilter; onreplay?: (from: ReplayFrom) => void } =
    $props();

  const PAGE = 2000;
  const durations = [
    { label: 'Any duration', value: undefined },
    { label: '≥ 10 ms', value: 10_000 },
    { label: '≥ 100 ms', value: 100_000 },
    { label: '≥ 1 s', value: 1_000_000 },
  ];

  let rows = $state.raw<QueryRecord[]>([]);
  let pending = $state.raw<QueryRecord[]>([]);
  let listeners = $state<ListenerStatus[]>([]);
  let selected = $state<QueryRecord>();
  let paused = $state(false);
  let exporting = $state(false);
  let deleting = $state<{ scope: DeleteScope; what: string }>();
  let deletedNote = $state('');
  let explaining = $state<QueryRecord>();
  let menu = $state<{ q: QueryRecord; x: number; y: number }>();
  let atTop = $state(true);
  let exhausted = $state(false);
  let loading = false;

  let text = $state('');
  let debouncedText = $state('');
  // svelte-ignore state_referenced_locally
  let listener = $state<number | undefined>(initial.listener);
  let connection = $state<number>();
  let status = $state<'ok' | 'error'>();
  let minDurationUs = $state<number>();
  // svelte-ignore state_referenced_locally
  let after = $state<number | undefined>(initial.after);
  // svelte-ignore state_referenced_locally
  const before = initial.before;
  let issuesOnly = $state(false);
  // svelte-ignore state_referenced_locally
  let rule = $state<Rule | undefined>(initial.rule);
  // svelte-ignore state_referenced_locally
  let fingerprint = $state<string | undefined>(initial.fingerprint);
  let tag = $state('');
  let debouncedTag = $state('');

  const filter = $derived<QueryFilter>({
    text: debouncedText || undefined,
    listener,
    connection,
    status,
    minDurationUs,
    after,
    before,
    issuesOnly,
    rule,
    fingerprint,
    tag: debouncedTag || undefined,
  });
  const names = $derived(new Map(listeners.map((l) => [l.id, l.name])));
  const name = (id: number) => names.get(id) ?? `listener ${id}`;

  let textTimer: ReturnType<typeof setTimeout>;
  $effect(() => {
    const value = text;
    clearTimeout(textTimer);
    textTimer = setTimeout(() => (debouncedText = value), 200);
  });

  let tagTimer: ReturnType<typeof setTimeout>;
  $effect(() => {
    const value = tag.trim();
    clearTimeout(tagTimer);
    tagTimer = setTimeout(() => (debouncedTag = value), 200);
  });

  $effect(() => {
    void reload(filter);
  });

  async function reload(f: QueryFilter) {
    loading = true;
    const page = await api.queries({ ...f, limit: PAGE });
    rows = page;
    pending = [];
    exhausted = page.length < PAGE;
    loading = false;
    if (selected && !page.some((q) => q.id === selected?.id)) selected = undefined;
  }

  async function loadOlder() {
    if (loading || exhausted || rows.length === 0) return;
    loading = true;
    const page = await api.queries({ ...filter, before: rows[rows.length - 1].id, limit: PAGE });
    rows = [...rows, ...page];
    exhausted = page.length < PAGE;
    loading = false;
  }

  function arrived(batch: QueryRecord[]) {
    if (paused) return;
    const fresh = batch.filter((q) => matches(q, filter)).reverse();
    if (!fresh.length) return;
    if (atTop) rows = [...fresh, ...rows];
    else pending = [...fresh, ...pending];
  }

  function showPending() {
    rows = [...pending, ...rows];
    pending = [];
  }

  function togglePause() {
    paused = !paused;
    if (!paused) void reload(filter);
  }

  function clear() {
    after = rows[0]?.id ?? after;
    selected = undefined;
  }

  async function copyWithParams(q: QueryRecord) {
    await navigator.clipboard.writeText(await api.inlineParams(q));
  }

  let unlisten: (() => void)[] = [];
  onMount(async () => {
    unlisten = [
      await listen<QueryRecord[]>('queries', (e) => arrived(e.payload)),
      await listen('listeners-changed', async () => (listeners = await api.listeners())),
    ];
    listeners = await api.listeners();
  });
  onDestroy(() => unlisten.forEach((u) => u()));
</script>

<header>
  <div class="title">
    <h1>Query log</h1>
    <span class="muted">
      {formatCount(rows.length)}{exhausted ? '' : '+'} queries, newest first{paused
        ? '. Paused.'
        : ''}
    </span>
    {#if deletedNote}<span role="status" class="muted">{deletedNote}</span>{/if}
  </div>
  <div class="controls">
    <input
      class="search"
      type="search"
      placeholder="Search SQL"
      aria-label="Search SQL"
      bind:value={text}
    />
    <input
      class="search tag-filter"
      type="search"
      placeholder="Tag: key=value"
      aria-label="Filter by tag"
      bind:value={tag}
    />
    <select aria-label="Listener" bind:value={listener}>
      <option value={undefined}>All listeners</option>
      {#each listeners as l (l.id)}
        <option value={l.id}>{l.name}</option>
      {/each}
    </select>
    <select aria-label="Status" bind:value={status}>
      <option value={undefined}>Any status</option>
      <option value="ok">OK</option>
      <option value="error">Errors</option>
    </select>
    <select aria-label="Minimum duration" bind:value={minDurationUs}>
      {#each durations as d (d.label)}
        <option value={d.value}>{d.label}</option>
      {/each}
    </select>
    <label class="check"><input type="checkbox" bind:checked={issuesOnly} /> Issues only</label>
    {#if fingerprint !== undefined || rule !== undefined}
      <button
        class="small chip"
        onclick={() => {
          fingerprint = undefined;
          rule = undefined;
        }}
      >
        {rule ? ruleTitle[rule] : 'One query shape'} <span aria-hidden="true">×</span><span
          class="sr-only"
        >
          Show all queries
        </span>
      </button>
    {/if}
    {#if connection !== undefined}
      <button class="small chip" onclick={() => (connection = undefined)}>
        conn #{connection} <span aria-hidden="true">×</span><span class="sr-only">
          Show all connections
        </span>
      </button>
    {/if}
    <button onclick={togglePause}>{paused ? 'Resume' : 'Pause'}</button>
    <button onclick={clear}>Clear</button>
    <button onclick={() => (exporting = true)}>Export</button>
    {#if can('admin')}
      <button
        class="danger"
        title="Delete the queries this view matches"
        onclick={() => (deleting = { scope: { kind: 'filter', filter }, what: 'this view' })}
      >
        Delete…
      </button>
    {/if}
    {#if onreplay && can('operator')}
      <button
        title="Send these statements to a database again and compare the timings"
        onclick={() =>
          onreplay({
            listener,
            connection,
            text: debouncedText || undefined,
            fingerprint,
            tag: debouncedTag || undefined,
          })}
      >
        Replay
      </button>
    {/if}
  </div>
</header>

<div class="split">
  <div class="list">
    <div class="row head" aria-hidden="true">
      <span>Time</span><span>Listener / conn</span><span>Query</span>
      <span class="num">Duration</span><span class="num">Rows</span><span>Flags</span>
    </div>
    {#if pending.length}
      <button class="new" onclick={showPending}>
        {formatCount(pending.length)} new {pending.length === 1 ? 'query' : 'queries'}
      </button>
    {/if}
    {#if rows.length === 0}
      <p class="empty muted">
        {after !== undefined
          ? 'Cleared. New queries show up here as they arrive.'
          : 'No queries yet. Point your app at a running listener and they show up here live.'}
      </p>
    {:else}
      <VirtualList
        items={rows}
        rowHeight={34}
        key={(q) => q.id}
        onscroll={(top) => {
          atTop = top < 4;
          if (atTop && pending.length) showPending();
        }}
        onend={loadOlder}
      >
        {#snippet row(q: QueryRecord)}
          <button
            class={['row', { on: selected?.id === q.id }]}
            aria-pressed={selected?.id === q.id}
            onclick={() => (selected = q)}
            oncontextmenu={(e) => {
              e.preventDefault();
              selected = q;
              menu = { q, x: e.clientX, y: e.clientY };
            }}
          >
            <span class="mono muted">{formatTime(q.startedAtMs)}</span>
            <span class="clip">{name(q.listener)} <span class="muted">#{q.connection}</span></span>
            <span class="mono clip sql">{q.sql}</span>
            <span class={['mono num', { slow: q.issues.some((i) => i.rule === 'slow_query') }]}>
              {formatDuration(q.durationUs)}
            </span>
            <span class="mono num">{q.rows === null ? '–' : formatCount(q.rows)}</span>
            <span class="flags">
              {#if q.error}<span class="pill err">{q.error.code}</span>{/if}
              {#each q.issues as issue (issue.rule)}
                <span class="pill warn" title={ruleTitle[issue.rule]}>{ruleLabel[issue.rule]}</span>
              {/each}
              {#if !q.error && !q.issues.length}<span class="pill ok">OK</span>{/if}
            </span>
          </button>
        {/snippet}
      </VirtualList>
    {/if}
  </div>
  {#if selected}
    <QueryDetail
      query={selected}
      listenerName={name(selected.listener)}
      engine={listeners.find((l) => l.id === selected?.listener)?.engine}
      onconnection={(id) => (connection = id)}
      onexplain={() => (explaining = selected)}
      ontag={(t) => (tag = debouncedTag = t)}
    />
  {/if}
</div>

<svelte:window
  onclick={() => (menu = undefined)}
  onkeydown={(e) => e.key === 'Escape' && (menu = undefined)}
/>

{#if menu}
  {const target = $derived(menu.q)}
  <div class="menu" role="menu" style:left="{menu.x}px" style:top="{menu.y}px">
    <button role="menuitem" onclick={() => copyWithParams(target)}>
      Copy query with parameters
    </button>
    <button role="menuitem" disabled={!can('operator')} onclick={() => (explaining = target)}>
      Explain this query
    </button>
    <button role="menuitem" onclick={() => (exporting = true)}>Export this query</button>
    {#if can('admin')}
      <button
        role="menuitem"
        onclick={() =>
          (deleting = { scope: { kind: 'queries', ids: [target.id] }, what: 'this query' })}
      >
        Delete this query
      </button>
    {/if}
  </div>
{/if}

{#if explaining}
  <ExplainDialog
    query={explaining}
    listenerName={name(explaining.listener)}
    onclose={() => (explaining = undefined)}
  />
{/if}

{#if deleting}
  <DeleteDialog
    scope={deleting.scope}
    what={deleting.what}
    onclose={() => (deleting = undefined)}
    ondeleted={(n) => {
      deleting = undefined;
      deletedNote = n === 1 ? 'Deleted 1 query.' : `Deleted ${n} queries.`;
      void reload(filter);
    }}
  />
{/if}

{#if exporting}
  <ExportDialog {filter} selectedId={selected?.id} onclose={() => (exporting = false)} />
{/if}

<style>
  .menu {
    position: fixed;
    z-index: 20;
    display: flex;
    flex-direction: column;
    min-width: 220px;
    border: 1px solid var(--rule);
    background: var(--side);
  }

  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 12px;
    padding: 16px 24px;
    border-bottom: 1px solid var(--rule);
  }

  .title {
    display: flex;
    flex: 1 1 240px;
    flex-direction: column;
    gap: 2px;
  }

  .controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .search {
    width: 220px;
  }

  .tag-filter {
    width: 140px;
  }

  .split {
    display: flex;
    flex: 1;
    min-height: 0;
  }

  .list {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }

  .row {
    display: grid;
    grid-template-columns: 96px 120px minmax(0, 1fr) 72px 52px 150px;
    gap: 10px;
    align-items: center;
    width: 100%;
    height: 34px;
    padding: 0 16px;
    border: 0;
    border-bottom: 1px solid var(--row);
    background: none;
    font-weight: 400;
    text-align: left;
  }

  .row:hover {
    background: var(--row);
  }

  .row.on {
    background: var(--row-hover);
    box-shadow: inset 2px 0 0 var(--phosphor);
  }

  .head {
    flex: none;
    border-bottom-color: var(--rule);
    color: var(--muted);
    font: 600 11px var(--font-mono);
    letter-spacing: 0.06em;
    text-transform: uppercase;
  }

  .head:hover {
    background: none;
  }

  .num {
    text-align: right;
  }

  .slow {
    color: var(--amber);
  }

  .flags {
    display: flex;
    gap: 4px;
    overflow: hidden;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 6px;
    white-space: nowrap;
  }

  .clip {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sql {
    color: var(--text);
  }

  .new {
    justify-content: center;
    border-color: var(--phosphor);
    color: var(--phosphor);
  }

  .empty {
    padding: 40px 24px;
    text-align: center;
  }
</style>
