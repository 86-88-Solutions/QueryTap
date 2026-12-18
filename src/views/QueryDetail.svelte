<script lang="ts">
  import { api, type Plan, type QueryRecord, can } from '../lib/api';
  import { formatCount, formatDuration, formatTime } from '../lib/format';
  import { ruleTitle } from '../lib/rules';
  import { prettySql } from '../lib/sql';
  import AskAiButton from './AskAiButton.svelte';
  import PlanHistory from './PlanHistory.svelte';
  import { nodeTimes } from '../lib/plan';
  import PlanNodeRow from './PlanNodeRow.svelte';

  let {
    query,
    listenerName,
    onconnection,
    onexplain,
    ontag,
  }: {
    query: QueryRecord;
    listenerName: string;
    onconnection: (id: number) => void;
    onexplain: () => void;
    ontag: (tag: string) => void;
  } = $props();

  let plan = $state<Plan | null>(null);

  $effect(() => {
    const id = query.id;
    plan = null;
    api.queryPlan(id).then((p) => {
      if (id === query.id) plan = p;
    });
  });

  let copied = $state(false);
  let copiedInlined = $state(false);
  const sql = $derived(prettySql(query.sql));

  async function copy() {
    await navigator.clipboard.writeText(query.sql);
    copied = true;
    setTimeout(() => (copied = false), 1500);
  }

  async function copyInlined() {
    await navigator.clipboard.writeText(await api.inlineParams(query.sql, query.params));
    copiedInlined = true;
    setTimeout(() => (copiedInlined = false), 1500);
  }
</script>

<aside aria-label="Query detail">
  <div class="meta">
    <strong>{listenerName}</strong>
    <span class="muted">conn #{query.connection} · {formatTime(query.startedAtMs)}</span>
  </div>
  <pre>{sql}</pre>
  <dl>
    <div>
      <dt class="label">Duration</dt>
      <dd>{formatDuration(query.durationUs)}</dd>
    </div>
    <div>
      <dt class="label">Rows</dt>
      <dd>{query.rows === null ? '–' : formatCount(query.rows)}</dd>
    </div>
    <div>
      <dt class="label">Command</dt>
      <dd>{query.command ?? '–'}</dd>
    </div>
    <div>
      <dt class="label">Protocol</dt>
      <dd>{query.protocol}</dd>
    </div>
  </dl>

  {#if query.tags.length}
    <h2>Request context</h2>
    <table class="tags">
      <tbody>
        {#each query.tags as tag, i (i)}
          <tr>
            <th scope="row">{tag.key}</th>
            <td class="mono">
              <button
                class="tag"
                title="Show queries with this tag"
                onclick={() => ontag(`${tag.key}=${tag.value}`)}
              >
                {tag.value}
              </button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}

  {#each query.issues as issue (issue.rule)}
    <div class="issue">
      <span class="pill warn">{ruleTitle[issue.rule]}</span>
      <p class:lines={issue.rule === 'blocked_by_lock'}>{issue.detail}</p>
      {#if issue.rule === 'blocked_by_lock'}
        {@const blocker = /^Blocking session: connection #(\d+)$/m.exec(issue.detail)}
        {#if blocker}
          <button class="small" onclick={() => onconnection(Number(blocker[1]))}>
            Show the blocking session's queries
          </button>
        {/if}
      {/if}
    </div>
  {/each}

  {#if plan}
    <h2>Plan</h2>
    <p class="muted">
      {plan.analyzed ? 'EXPLAIN ANALYZE' : 'EXPLAIN'}, run automatically because the query was slow
    </p>
    <ul class="tree">
      <PlanNodeRow node={plan.root} times={nodeTimes(plan)} />
    </ul>
    <PlanHistory query={query.id} />
  {/if}

  {#if query.error}
    <div class="error" role="alert">
      <span class="pill err">{query.error.severity} {query.error.code}</span>
      <p>{query.error.message}</p>
    </div>
  {/if}

  {#if query.params.length}
    <h2>Parameters</h2>
    <table>
      <tbody>
        {#each query.params as value, i (i)}
          <tr>
            <th scope="row">${i + 1}</th>
            <td class="mono">
              {#if value === null}<span class="muted">NULL</span>{:else}{value}{/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}

  {#if query.response}
    <h2>Response</h2>
    <div class="scroll">
      <table class="rows">
        <thead>
          <tr>
            {#each query.response.columns as column, i (i)}<th scope="col">{column}</th>{/each}
          </tr>
        </thead>
        <tbody>
          {#each query.response.rows as row, r (r)}
            <tr>
              {#each row as value, c (c)}
                <td class="mono">
                  {#if value === null}<span class="muted">NULL</span>{:else}{value}{/if}
                </td>
              {/each}
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    {#if query.response.truncated}
      <p class="muted">Showing the first {query.response.rows.length} rows.</p>
    {/if}
  {/if}

  <div class="actions">
    <button class="small" onclick={copy}>{copied ? 'Copied' : 'Copy SQL'}</button>
    {#if query.params.length}
      <button class="small" onclick={copyInlined}>
        {copiedInlined ? 'Copied' : 'Copy with parameters'}
      </button>
    {/if}
    <button class="small" disabled={!can('operator')} onclick={onexplain}>Explain</button>
    <AskAiButton request={{ queryId: query.id }} />
    <button class="small" onclick={() => onconnection(query.connection)}>
      Only this connection
    </button>
  </div>
</aside>

<style>
  .tree {
    margin: 0;
    padding: 0;
  }

  .scroll {
    overflow-x: auto;
  }

  .rows th {
    text-align: left;
    white-space: nowrap;
  }

  aside > :global(*) {
    flex-shrink: 0;
  }

  aside {
    display: flex;
    flex-direction: column;
    gap: 14px;
    flex: 0 0 380px;
    padding: 16px;
    overflow-y: auto;
    border-left: 1px solid var(--rule);
    background: var(--side);
  }

  .meta {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  pre {
    flex-shrink: 0;
    margin: 0;
    padding: 12px;
    overflow-x: auto;
    border: 1px solid var(--rule);
    background: var(--bg);
    color: var(--phosphor);
    font: 12px/1.5 var(--font-mono);
    white-space: pre-wrap;
    word-break: break-word;
  }

  dl {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
    margin: 0;
  }

  dd {
    margin: 2px 0 0;
    font-family: var(--font-mono);
  }

  .error {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px;
    border: 1px solid var(--red);
    background: var(--red-bg);
  }

  .error p,
  .issue p.lines {
    white-space: pre-wrap;
  }

  .issue p {
    margin: 0;
  }

  .issue button {
    align-self: flex-start;
  }

  .issue {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px;
    border: 1px solid var(--amber);
    background: var(--amber-bg);
  }

  .tags th {
    width: auto;
    padding-right: 12px;
    white-space: nowrap;
  }
  .tag {
    all: unset;
    cursor: pointer;
    text-decoration: underline dotted;
    overflow-wrap: anywhere;
  }
  .tag:focus-visible {
    outline: 2px solid currentColor;
  }
  table th {
    width: 48px;
    text-transform: none;
  }

  td {
    word-break: break-all;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
</style>
