<script lang="ts">
  import Self from './PlanNodeRow.svelte';
  import type { PlanNode } from '../lib/api';
  import { formatCount, formatDuration } from '../lib/format';

  let {
    node,
    total,
    depth = 0,
  }: { node: PlanNode; total: number | null; depth?: number } = $props();

  const share = $derived(total && node.actualMs !== null ? Math.min(1, node.actualMs / total) : 0);
  const seqScan = $derived(
    node.kind === 'Seq Scan' && ((node.rows ?? 0) >= 10000 || (node.totalCost ?? 0) >= 500),
  );
  const misestimate = $derived.by(() => {
    if (node.actualRows === null || node.rows === null) return false;
    return node.actualRows >= 10 * Math.max(node.rows, 1);
  });
</script>

<li style:--depth={depth}>
  <div class="row">
    <span class="kind">{node.kind}</span>
    {#if node.relation}<span class="mono">{node.relation}</span>{/if}
    {#if seqScan}<span class="pill warn">Full scan of a big table</span>{/if}
    {#if misestimate}<span class="pill warn">Rows underestimated</span>{/if}
    <span class="spacer"></span>
    <span class="muted mono">
      cost {node.totalCost ?? '–'} · est {formatCount(node.rows ?? 0)} rows
      {#if node.actualMs !== null}
        · actual {formatCount(node.actualRows ?? 0)} rows × {node.loops} ·
        {formatDuration(node.actualMs * 1000)}
      {/if}
    </span>
  </div>
  {#if share > 0}
    <div class="bar" aria-hidden="true"><span style:width="{share * 100}%"></span></div>
  {/if}
  {#each node.details as d (d.label)}
    <div class="detail muted">
      <span class="label">{d.label}</span> <span class="mono">{d.value}</span>
    </div>
  {/each}
  {#if node.children.length}
    <ul>
      {#each node.children as child, i (i)}
        <Self node={child} {total} depth={depth + 1} />
      {/each}
    </ul>
  {/if}
</li>

<style>
  li {
    list-style: none;
  }

  ul {
    margin: 0;
    padding: 0 0 0 18px;
    border-left: 1px solid var(--rule);
  }

  li {
    padding: 6px 0 2px;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
  }

  .kind {
    font-weight: 600;
  }

  .spacer {
    flex: 1;
  }

  .bar {
    height: 3px;
    margin: 4px 0;
    background: var(--rule);
  }

  .bar span {
    display: block;
    height: 100%;
    background: var(--phosphor);
  }

  .detail {
    padding-left: 2px;
    font-size: 12px;
  }
</style>
