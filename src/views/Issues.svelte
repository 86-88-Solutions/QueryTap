<script lang="ts">
  import { listen } from '@tauri-apps/api/event';
  import { onDestroy, onMount } from 'svelte';
  import { api, type IssueGroup, type Rule } from '../lib/api';
  import { formatCount, formatTime } from '../lib/format';
  import { ruleLabel, ruleTitle } from '../lib/rules';

  let { onshow }: { onshow: (group: IssueGroup) => void } = $props();

  let groups = $state<IssueGroup[]>([]);
  let rule = $state<Rule>();
  const shown = $derived(rule ? groups.filter((g) => g.rule === rule) : groups);
  const counts = $derived(
    groups.reduce<Partial<Record<Rule, number>>>((acc, g) => {
      acc[g.rule] = (acc[g.rule] ?? 0) + g.count;
      return acc;
    }, {}),
  );

  const refresh = async () => (groups = await api.issueGroups());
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
              <td><button class="small" onclick={() => onshow(g)}>Show queries</button></td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>

<style>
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
