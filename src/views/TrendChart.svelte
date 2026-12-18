<script lang="ts">
  import type { TrendPoint } from '../lib/api';
  import { formatCount, formatDuration } from '../lib/format';

  let { points, fromMs, bucketMs }: { points: TrendPoint[]; fromMs: number; bucketMs: number } =
    $props();

  const W = 640;
  const H = 160;
  const PAD = 4;
  const maxCalls = $derived(Math.max(1, ...points.map((p) => p.calls)));
  const maxP95 = $derived(Math.max(1, ...points.map((p) => p.p95Us)));
  const step = $derived(W / Math.max(1, points.length));
  const y = (value: number, max: number) => H - PAD - (value / max) * (H - 2 * PAD);
  const line = $derived(
    points
      .map((p, i) => (p.calls ? `${i * step + step / 2},${y(p.p95Us, maxP95)}` : ''))
      .filter(Boolean)
      .join(' '),
  );
  const stamp = (ms: number) =>
    new Date(ms).toLocaleString(undefined, {
      month: 'short',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    });
  let hover = $state<number>();
  const shown = $derived(hover === undefined ? undefined : points[hover]);
</script>

<figure>
  <div class="legend">
    <span><i class="calls"></i>Calls (up to {formatCount(maxCalls)})</span>
    <span><i class="p95"></i>p95 (up to {formatDuration(maxP95)})</span>
    {#if shown && hover !== undefined}
      <span class="mono" role="status">
        {stamp(fromMs + hover * bucketMs)}: {formatCount(shown.calls)} calls, {formatDuration(
          shown.p95Us,
        )} p95, {formatDuration(shown.totalUs)} total
      </span>
    {/if}
  </div>
  <svg
    viewBox="0 0 {W} {H}"
    preserveAspectRatio="none"
    role="img"
    aria-label="Calls and p95 per {formatDuration(bucketMs * 1000)} bucket"
    onmouseleave={() => (hover = undefined)}
  >
    {#each points as p, i (i)}
      <rect
        class="hit"
        x={i * step}
        width={step}
        y="0"
        height={H}
        role="presentation"
        onmouseenter={() => (hover = i)}
      />
      {#if p.calls}
        <rect
          class="calls"
          class:on={hover === i}
          x={i * step + 1}
          width={Math.max(1, step - 2)}
          y={y(p.calls, maxCalls)}
          height={H - PAD - y(p.calls, maxCalls)}
        />
      {/if}
    {/each}
    {#if line}<polyline class="p95" points={line} vector-effect="non-scaling-stroke" />{/if}
  </svg>
  <figcaption class="muted mono">
    <span>{stamp(fromMs)}</span>
    <span>{stamp(fromMs + points.length * bucketMs)}</span>
  </figcaption>
</figure>

<style>
  figure {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  svg {
    width: 100%;
    height: 160px;
    border-bottom: 1px solid var(--rule);
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 16px;
    font-size: 12px;
  }

  .legend i {
    display: inline-block;
    width: 10px;
    height: 10px;
    margin-right: 6px;
    vertical-align: -1px;
  }

  i.calls,
  rect.calls {
    fill: var(--phosphor);
    background: var(--phosphor);
    opacity: 0.35;
  }

  rect.calls.on {
    opacity: 0.6;
  }

  i.p95 {
    background: var(--amber);
    height: 2px;
    vertical-align: 3px;
  }

  .p95 {
    fill: none;
    stroke: var(--amber);
    stroke-width: 2;
    stroke-linejoin: round;
  }

  .hit {
    fill: transparent;
  }

  figcaption {
    display: flex;
    justify-content: space-between;
    font-size: 12px;
  }
</style>
