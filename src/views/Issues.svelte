<script lang="ts">
  import { listen } from '@tauri-apps/api/event';
  import { onDestroy, onMount } from 'svelte';
  import { api, type IssueGroup, type Rechecked, type Rule, can } from '../lib/api';
  import { formatCount, formatTime } from '../lib/format';
  import AskAiButton from './AskAiButton.svelte';
  import { ruleLabel, ruleTitle } from '../lib/rules';

  let {
    onshow,
    onburst,
  }: { onshow: (group: IssueGroup) => void; onburst: (group: IssueGroup) => void } = $props();

  let groups = $state<IssueGroup[]>([]);
  let rule = $state<Rule>();
  const shown = $derived(rule ? groups.filter((g) => g.rule === rule) : groups);
  const counts = $derived(
    groups.reduce<Partial<Record<Rule, number>>>((acc, g) => {
      acc[g.rule] = (acc[g.rule] ?? 0) + g.count;
      return acc;
    }, {}),
  );

  let muted = $state<string[]>([]);
  let fromTime = $state('');
  let toTime = $state('');
  let rechecked = $state<Rechecked>();
  let rechecking = $state(false);

  const refresh = async () => {
    [groups, muted] = [await api.issueGroups(), (await api.tuning())?.muted ?? []];
  };

  async function mute(fingerprint: string) {
    await api.muteQuery(fingerprint);
    await refresh();
  }

  async function unmute(fingerprint: string) {
    await api.unmuteQuery(fingerprint);
    await refresh();
  }

  async function recheck() {
    const from = new Date(fromTime).getTime();
    const to = new Date(toTime).getTime();
    if (Number.isNaN(from) || Number.isNaN(to) || to <= from) return;
    rechecking = true;
    try {
      rechecked = await api.recheck(from, to);
      await refresh();
    } finally {
      rechecking = false;
    }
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
    await refresh();
  });
  onDestroy(() => {
    clearInterval(timer);
    unlisten?.();
  });
</script>

<header>
  <div>
    <h1>Issues</h1>
    <p class="muted">Queries the detection rules flagged, grouped by rule and query shape.</p>
  </div>
</header>

<div class="body">
  <div class="tabs" role="group" aria-label="Rule">
    <button aria-pressed={rule === undefined} onclick={() => (rule = undefined)}>All</button>
    {#each Object.keys(ruleTitle) as Rule[] as r (r)}
      <button aria-pressed={rule === r} onclick={() => (rule = r)}>
        {ruleTitle[r]} <span class="muted">{formatCount(counts[r] ?? 0)}</span>
      </button>
    {/each}
  </div>

  {#if shown.length === 0}
    <section class="panel empty">
      <h2>No issues</h2>
      <p class="muted">Nothing the rules flag has gone through your listeners yet.</p>
    </section>
  {:else}
    <div class="panel">
      <table>
        <thead>
          <tr>
            <th>Rule</th>
            <th>Query shape</th>
            <th class="num">Count</th>
            <th>Last seen</th>
            <th><span class="sr-only">Actions</span></th>
          </tr>
        </thead>
        <tbody>
          {#each shown as g (g.rule + g.fingerprint)}
            <tr>
              <td><span class="pill warn">{ruleLabel[g.rule]}</span></td>
              <td>
                <div class="mono shape">{g.fingerprint}</div>
                <div class="muted detail">{g.detail}</div>
              </td>
              <td class="mono num">{formatCount(g.count)}</td>
              <td class="mono muted">{formatTime(g.lastSeenMs)}</td>
              <td class="actions">
                {#if g.firstQuery && g.lastQuery}
                  <button class="small" onclick={() => onburst(g)}>Show burst</button>
                {/if}
                <button class="small" onclick={() => onshow(g)}>Show queries</button>
                <AskAiButton
                  request={{
                    queryId: g.latestQuery,
                    findings: [{ rule: g.rule, detail: g.detail }],
                  }}
                />
                <button
                  class="small"
                  disabled={!can('operator')}
                  onclick={() => mute(g.fingerprint)}
                >
                  Mute<span class="sr-only"> this query</span>
                </button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}

  <section class="panel tools">
    <h2>Check stored queries again</h2>
    <p class="muted">
      Pick a time range and run the rules on the queries captured in it with your current settings.
      The slow query, N+1, SELECT *, UPDATE or DELETE without WHERE, LIKE, LIMIT, error spike and
      lock conflict rules are replaced. Rules that need live connection data keep what they found.
    </p>
    <div class="range">
      <label>
        <span class="label">From</span>
        <input type="datetime-local" bind:value={fromTime} />
      </label>
      <label>
        <span class="label">To</span>
        <input type="datetime-local" bind:value={toTime} />
      </label>
      <button onclick={recheck} disabled={rechecking || !fromTime || !toTime || !can('operator')}>
        Check again
      </button>
    </div>
    {#if rechecked}
      <p class="muted" role="status">
        Checked {formatCount(rechecked.queries)} queries and found {formatCount(rechecked.issues)} issues.
      </p>
    {/if}
  </section>

  {#if muted.length > 0}
    <section class="panel tools">
      <h2>Muted queries</h2>
      <ul>
        {#each muted as fingerprint (fingerprint)}
          <li>
            <span class="mono shape">{fingerprint}</span>
            <button class="small" disabled={!can('operator')} onclick={() => unmute(fingerprint)}>
              Unmute<span class="sr-only"> {fingerprint}</span>
            </button>
          </li>
        {/each}
      </ul>
    </section>
  {/if}
</div>

<style>
  .tools {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px;
  }

  .tools p,
  .tools h2 {
    margin: 0;
  }

  .range {
    display: flex;
    align-items: flex-end;
    gap: 16px;
  }

  .tools ul {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .tools li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
  }

  .actions {
    display: flex;
    gap: 8px;
    white-space: nowrap;
  }

  header {
    padding: 16px 24px;
    border-bottom: 1px solid var(--rule);
  }

  p {
    margin: 4px 0 0;
  }

  .body {
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 24px;
  }

  .tabs {
    display: flex;
    gap: 8px;
  }

  .tabs button[aria-pressed='true'] {
    border-color: var(--phosphor);
    color: var(--phosphor);
  }

  .shape {
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    word-break: break-word;
  }

  .detail {
    margin-top: 2px;
    font-size: 12px;
  }

  .num {
    text-align: right;
  }

  .empty {
    padding: 40px;
    text-align: center;
  }
</style>
