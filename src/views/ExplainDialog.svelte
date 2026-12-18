<script lang="ts" module>
  // Passwords live for this run of the app only, per listener, and never reach storage.
  const passwords: Record<number, string> = {};
</script>

<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Plan, type PlanEntry, type QueryRecord } from '../lib/api';
  import { formatDuration, formatTime } from '../lib/format';
  import { nodeTimes, planText } from '../lib/plan';
  import AskAiButton from './AskAiButton.svelte';
  import PlanNodeRow from './PlanNodeRow.svelte';

  let {
    query,
    listenerName,
    onclose,
  }: { query: QueryRecord; listenerName: string; onclose: () => void } = $props();

  let sql = $state('');
  let user = $state('');
  let database = $state('');
  // svelte-ignore state_referenced_locally
  let password = $state(passwords[query.listener] ?? '');
  let writes = $state(false);
  let confirmed = $state(false);
  let busy = $state(false);
  let failure = $state('');
  let plan = $state<Plan>();
  let postgres = $state(false);
  let buffers = $state(false);
  let copied = $state('');
  let history = $state<PlanEntry[]>([]);
  let against = $state<number>();
  let past = $state<Plan | null>();
  const times = $derived(plan ? nodeTimes(plan) : new Map());
  const pastTimes = $derived(past ? nodeTimes(past) : new Map());

  onMount(async () => {
    void api
      .listeners()
      .then((ls) => (postgres = ls?.find((l) => l.id === query.listener)?.engine === 'postgres'))
      .catch(() => undefined);
    void api
      .planHistory(query.id)
      .then((list) => (history = list ?? []))
      .catch(() => undefined);
    sql = await api.inlineParams(query.sql, query.params);
    const login = await api.explainLogin(query.connection).catch(() => undefined);
    user = login?.user ?? '';
    database = login?.database ?? '';
  });

  $effect(() => {
    const text = sql;
    if (!text.trim()) return;
    void api.explainWrites(query.listener, text).then((w) => {
      if (text === sql) writes = w;
    });
  });

  async function run(analyze: boolean) {
    busy = true;
    failure = '';
    passwords[query.listener] = password;
    try {
      plan = await api.explainQuery({
        listener: query.listener,
        user,
        database,
        password,
        sql,
        analyze,
        buffers: analyze && postgres && buffers,
        confirmWrites: confirmed,
      });
    } catch (e) {
      failure = String(e);
      plan = undefined;
    }
    busy = false;
  }

  async function copy(kind: 'text' | 'json') {
    if (!plan) return;
    const text = kind === 'text' ? planText(plan) : JSON.stringify(plan, null, 2);
    await navigator.clipboard.writeText(text);
    copied = kind === 'text' ? 'Copied the plan as text.' : 'Copied the plan as JSON.';
  }

  $effect(() => {
    const id = against;
    past = undefined;
    if (id === undefined) return;
    void api.historyPlan(id).then((p) => {
      if (against === id) past = p;
    });
  });

  const summary = (p: Plan) =>
    [
      p.executionMs !== null ? `execution ${formatDuration(p.executionMs * 1000)}` : '',
      p.root.totalCost !== null ? `cost ${Math.round(p.root.totalCost)}` : '',
    ]
      .filter(Boolean)
      .join(' · ');
</script>

<div class="backdrop">
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="explain-title">
    <h2 id="explain-title">Explain a query on {listenerName}</h2>
    <label>
      <span class="label">Statement</span>
      <textarea bind:value={sql} rows="5" spellcheck="false" aria-label="Statement"></textarea>
    </label>
    <div class="login">
      <label>
        <span class="label">User</span>
        <input bind:value={user} aria-label="User" autocomplete="off" />
      </label>
      <label>
        <span class="label">Database</span>
        <input bind:value={database} aria-label="Database" autocomplete="off" />
      </label>
      <label>
        <span class="label">Password</span>
        <input type="password" bind:value={password} aria-label="Password" autocomplete="off" />
      </label>
    </div>
    <p class="muted">
      QueryTap connects to the upstream database with this login. The password stays in memory until
      you close the app.
    </p>
    {#if writes}
      <div class="warning" role="alert">
        <p>
          This statement may change data. Explain analyze runs it for real inside a transaction that
          is rolled back. Rows are restored, but sequences, locks and side effects of functions are
          not.
        </p>
        <label>
          <input type="checkbox" bind:checked={confirmed} /> Run it anyway, inside a rolled-back transaction
        </label>
      </div>
    {/if}
    <div class="actions">
      <button class="small" disabled={busy || !sql.trim()} onclick={() => run(false)}>
        Explain
      </button>
      <button
        class="small"
        disabled={busy || !sql.trim() || (writes && !confirmed)}
        onclick={() => run(true)}
      >
        Explain analyze
      </button>
      {#if postgres}
        <label class="inline">
          <input type="checkbox" bind:checked={buffers} /> Buffers and I/O timing
        </label>
      {/if}
      <span class="spacer"></span>
      <button class="small" onclick={onclose}>Close</button>
    </div>
    {#if failure}
      <div class="error" role="alert"><p>{failure}</p></div>
    {/if}
    {#if plan}
      <section aria-label="Plan">
        <p class="muted">
          {plan.analyzed ? 'Explain analyze' : 'Explain'}
          {#if plan.planningMs !== null}· planning {formatDuration(plan.planningMs * 1000)}{/if}
          {#if plan.executionMs !== null}· execution {formatDuration(plan.executionMs * 1000)}{/if}
        </p>
        <div class="actions">
          <AskAiButton request={{ queryId: query.id, plan }} label="Ask AI about this plan" />
          <button class="small" onclick={() => copy('text')}>Copy as text</button>
          <button class="small" onclick={() => copy('json')}>Copy as JSON</button>
          {#if history.length}
            <select class="small" aria-label="Compare with" bind:value={against}>
              <option value={undefined}>Compare with a past plan…</option>
              {#each history as e (e.id)}
                <option value={e.id}>
                  {formatTime(e.atMs)} · cost {e.cost === null ? '–' : Math.round(e.cost)}
                  {e.worse ? ' · worse' : ''}
                </option>
              {/each}
            </select>
          {/if}
          {#if copied}<span class="muted" role="status">{copied}</span>{/if}
        </div>
        {#if against !== undefined && past}
          <div class="compare">
            <section aria-label="This plan">
              <h3>This plan</h3>
              <p class="muted mono">{summary(plan)}</p>
              <ul class="tree"><PlanNodeRow node={plan.root} {times} /></ul>
            </section>
            <section aria-label="Past plan">
              <h3>Past plan</h3>
              <p class="muted mono">{summary(past)}</p>
              <ul class="tree"><PlanNodeRow node={past.root} times={pastTimes} /></ul>
            </section>
          </div>
        {:else}
          <ul class="tree">
            <PlanNodeRow node={plan.root} {times} />
          </ul>
        {/if}
      </section>
    {/if}
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 30;
    display: flex;
    align-items: center;
    justify-content: center;
    background: rgb(0 0 0 / 0.55);
  }

  .dialog {
    display: flex;
    flex-direction: column;
    gap: 12px;
    width: min(920px, 94vw);
    max-height: 92vh;
    padding: 20px;
    overflow-y: auto;
    border: 1px solid var(--rule);
    background: var(--side);
  }

  h2 {
    margin: 0;
  }

  textarea {
    width: 100%;
    box-sizing: border-box;
    font: 12px/1.5 var(--font-mono);
  }

  .login {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 12px;
  }

  .warning,
  .error {
    padding: 10px;
    border: 1px solid var(--amber);
    background: var(--amber-bg);
  }

  .error {
    border-color: var(--red);
    background: var(--red-bg);
  }

  .warning p,
  .error p {
    margin: 0 0 6px;
  }

  .actions {
    display: flex;
    gap: 8px;
  }

  .spacer {
    flex: 1;
  }

  .tree {
    margin: 0;
    padding: 0;
  }

  .inline {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
  }

  .compare {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 16px;
  }

  .compare h3 {
    margin: 0;
  }

  .compare p {
    margin: 2px 0 6px;
  }
</style>
