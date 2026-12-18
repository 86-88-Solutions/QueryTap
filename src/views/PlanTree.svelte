<script lang="ts">
  import type { Plan, PlanNode } from '../lib/api';
  import { findingMarks, findingTitle, nodeTimes, type NodeTime } from '../lib/plan';
  import PlanNodeRow from './PlanNodeRow.svelte';

  let { plan, times }: { plan: Plan; times?: Map<PlanNode, NodeTime> } = $props();

  const nodeTime = $derived(times ?? nodeTimes(plan));
  const marks = $derived(findingMarks(plan));
  const findings = $derived(plan.findings ?? []);
  let tree: HTMLUListElement | undefined = $state();

  /** Rows render root first, then each child in order, the same order findings count nodes. */
  function show(index: number) {
    const row = tree?.querySelectorAll<HTMLElement>('[data-plan-node]')[index];
    row?.scrollIntoView?.({ block: 'nearest' });
    row?.focus();
  }
</script>

{#if findings.length}
  <ul class="findings" aria-label="Plan findings">
    {#each findings as f, i (i)}
      <li>
        <button class="link" onclick={() => show(f.node)}>{findingTitle[f.kind] ?? f.kind}</button>
        <span class="muted">{f.detail}</span>
      </li>
    {/each}
  </ul>
{/if}
<ul class="tree" bind:this={tree}>
  <PlanNodeRow node={plan.root} times={nodeTime} {marks} />
</ul>

<style>
  .tree,
  .findings {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .findings {
    margin-bottom: 10px;
  }

  .findings li {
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
  }
</style>
