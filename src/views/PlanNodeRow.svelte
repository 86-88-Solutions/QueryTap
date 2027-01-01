<script lang="ts">
  import Self from './PlanNodeRow.svelte';
  import type { PlanFinding, PlanNode } from '../lib/api';
  import { formatCount, formatDuration } from '../lib/format';
  import { describeFactor, estimateFactor, findingTitle, type NodeTime } from '../lib/plan';

  let {
    node,
    times,
    marks = new Map(),
    depth = 0,
  }: {
    node: PlanNode;
    times: Map<PlanNode, NodeTime>;
    marks?: Map<PlanNode, PlanFinding[]>;
    depth?: number;
  } = $props();

  const time = $derived(times.get(node));
  const bigScan = $derived(
    (marks.get(node) ?? []).some((f) => f.kind === 'full_scan') ||
      (node.kind === 'Seq Scan' && ((node.rows ?? 0) >= 10000 || (node.totalCost ?? 0) >= 500)),
  );
  const factor = $derived(estimateFactor(node));
  const misestimate = $derived(factor !== undefined && factor >= 10);
  const percent = (share: number) =>
    share >= 0.01 || share === 0 ? Math.round(share * 100) : '<1';
  const b = $derived(node.buffers);
  // Full scans and estimates have pills of their own, which old saved plans get too.
  const problems = $derived(
    (marks.get(node) ?? []).filter((f) => f.kind !== 'full_scan' && f.kind !== 'bad_estimate'),
  );
</script>

<li style:--depth={depth} class={{ hot: time?.hot }} data-plan-node tabindex="-1">
  <div class="row">
    <span class="kind">{node.kind}</span>
    {#if node.relation}<span class="mono">{node.relation}</span>{/if}
    {#if time?.slowest}<span class="pill err">Slowest node</span>{/if}
    {#if bigScan}<span class="pill warn">Full scan of a big table</span>{/if}
    {#if misestimate}<span class="pill warn">Rows underestimated</span>{/if}
    {#each problems as f (f.kind)}
      <span class="pill warn" title={f.detail}>{findingTitle[f.kind] ?? f.kind}</span>
    {/each}
    <span class="spacer"></span>
    {#if time}
      <span class="mono self" title="Time in this node without its children">
        self {formatDuration(time.selfMs * 1000)} · {percent(time.share)}%
      </span>
    {/if}
  </div>
  {#if time}
    <div class="bar" aria-hidden="true"><span style:width="{time.share * 100}%"></span></div>
  {/if}
  <div class="facts muted mono">
    cost {node.totalCost ?? '–'} · est {formatCount(node.rows ?? 0)} rows
    {#if node.actualMs !== null}
      · actual {formatCount(node.actualRows ?? 0)} rows × {node.loops ?? 1}
      {#if factor !== undefined}({describeFactor(factor)}){/if}
      · total {formatDuration(node.actualMs * 1000)}
    {/if}
  </div>
  {#if b}
    <div class="facts muted mono">
      buffers hit {formatCount(b.sharedHit)} · read {formatCount(b.sharedRead)}
      {#if b.sharedDirtied}· dirtied {formatCount(b.sharedDirtied)}{/if}
      {#if b.sharedWritten}· written {formatCount(b.sharedWritten)}{/if}
      {#if b.tempRead || b.tempWritten}
        · temp {formatCount(b.tempRead)} read, {formatCount(b.tempWritten)} written
      {/if}
      {#if b.ioReadMs !== null}· I/O read {formatDuration(b.ioReadMs * 1000)}{/if}
      {#if b.ioWriteMs !== null}· I/O write {formatDuration(b.ioWriteMs * 1000)}{/if}
    </div>
  {/if}
  {#each node.details as d (d.label)}
    <div class="detail muted">
      <span class="label">{d.label}</span> <span class="mono">{d.value}</span>
    </div>
  {/each}
  {#if node.children.length}
    <ul>
      {#each node.children as child, i (i)}
        <Self node={child} {times} {marks} depth={depth + 1} />
      {/each}
    </ul>
  {/if}
</li>

<style>
  li {
    list-style: none;
    padding: 6px 0 2px;
  }

  ul {
    margin: 0;
    padding: 0 0 0 18px;
    border-left: 1px solid var(--rule);
  }

  li:focus {
    outline: none;
  }

  li:focus > .row {
    outline: 2px solid var(--amber);
    outline-offset: 2px;
  }

  li.hot > ul {
    border-left-color: var(--amber);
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

  li.hot > .row .kind {
    color: var(--amber);
  }

  .spacer {
    flex: 1;
  }

  .self {
    font-size: 12px;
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

  li.hot > .bar span {
    background: var(--amber);
  }

  .facts,
  .detail {
    padding-left: 2px;
    font-size: 12px;
  }
</style>
