<script lang="ts">
  import { api, type Plan, type PlanEntry } from '../lib/api';
  import { formatTime } from '../lib/format';
  import { nodeTimes } from '../lib/plan';
  import PlanNodeRow from './PlanNodeRow.svelte';

  let { query }: { query: number } = $props();

  let entries = $state<PlanEntry[]>([]);
  let chosen = $state<number[]>([]);
  let plans = $state<{ old: Plan | null; new: Plan | null } | null>(null);

  $effect(() => {
    const id = query;
    entries = [];
    chosen = [];
    plans = null;
    api.planHistory(id).then((list) => {
      if (id === query) entries = list;
    });
  });

  // The older of two chosen plans is shown on the left.
  async function toggle(id: number) {
    chosen = chosen.includes(id) ? chosen.filter((c) => c !== id) : [...chosen, id].slice(-2);
    plans = null;
    if (chosen.length !== 2) return;
    const [older, newer] = [...chosen].sort((a, b) => a - b);
    const [old, current] = await Promise.all([api.historyPlan(older), api.historyPlan(newer)]);
    if (chosen.length === 2) plans = { old, new: current };
  }
</script>

{#if entries.length > 1}
  <h2>Plan history</h2>
  <p class="muted">Choose two plans to compare them.</p>
  <ul class="history">
    {#each entries as e (e.id)}
      <li>
        <label>
          <input
            type="checkbox"
            checked={chosen.includes(e.id)}
            onchange={() => toggle(e.id)}
            aria-label="Plan from {formatTime(e.atMs)}"
          />
          <span>{formatTime(e.atMs)}</span>
          <span class="muted mono">cost {e.cost === null ? '–' : Math.round(e.cost)}</span>
          {#if e.worse}<span class="pill warn" title={e.reason}>Worse</span>{/if}
        </label>
      </li>
    {/each}
  </ul>
  {#if plans}
    <div class="compare">
      {#each [['Older', plans.old], ['Newer', plans.new]] as const as [title, plan] (title)}
        <section aria-label="{title} plan">
          <h3>{title}</h3>
          {#if plan}
            <ul class="tree">
              <PlanNodeRow node={plan.root} times={nodeTimes(plan)} />
            </ul>
          {/if}
        </section>
      {/each}
    </div>
  {/if}
{/if}

<style>
  .history,
  .tree {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  label {
    display: flex;
    align-items: baseline;
    gap: 8px;
    padding: 2px 0;
  }

  .compare {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 16px;
    margin-top: 8px;
  }

  .compare section {
    min-width: 0;
  }

  h3 {
    margin: 0 0 4px;
    font-size: 13px;
  }
</style>
