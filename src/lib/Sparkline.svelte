<script lang="ts">
  import type { TrendPoint } from './api';
  import { formatCount, formatDuration } from './format';

  let { points }: { points: TrendPoint[] } = $props();

  const W = 96;
  const H = 24;
  const maxCalls = $derived(Math.max(1, ...points.map((p) => p.calls)));
  const maxP95 = $derived(Math.max(1, ...points.map((p) => p.p95Us)));
  const step = $derived(W / Math.max(1, points.length));
  const line = $derived(
    points
      .map((p, i) =>
        p.calls ? `${i * step + step / 2},${H - 1 - (p.p95Us / maxP95) * (H - 4)}` : '',
      )
      .filter(Boolean)
      .join(' '),
  );
  const label = $derived(
    `Up to ${formatCount(maxCalls)} calls and ${formatDuration(maxP95)} p95 per bucket`,
  );
</script>

<svg width={W} height={H} viewBox="0 0 {W} {H}" role="img" aria-label={label}>
  {#each points as p, i (i)}
    {#if p.calls}
      <rect
        class="calls"
        x={i * step + 0.5}
        width={Math.max(1, step - 1)}
        y={H - (p.calls / maxCalls) * H}
        height={(p.calls / maxCalls) * H}
      />
    {/if}
  {/each}
  {#if line}<polyline class="p95" points={line} />{/if}
</svg>

<style>
  svg {
    display: block;
  }

  .calls {
    fill: var(--phosphor);
    opacity: 0.3;
  }

  .p95 {
    fill: none;
    stroke: var(--amber);
    stroke-width: 1.5;
    stroke-linejoin: round;
  }
</style>
