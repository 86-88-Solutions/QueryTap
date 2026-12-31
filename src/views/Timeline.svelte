<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import {
    api,
    type ListenerStatus,
    type QueryRecord,
    type Rule,
    type Timeline,
    type TimelineFilter,
  } from '../lib/api';
  import { formatCount, formatDuration, formatTime } from '../lib/format';
  import { ruleTitle } from '../lib/rules';
  import {
    type Colors,
    LABEL_W,
    MAX_SPAN,
    type Prepared,
    type View,
    draw,
    hit,
    markerAt,
    pan,
    prepare,
    zoom,
  } from '../lib/timeline';
  import AskAiButton from './AskAiButton.svelte';
  import ExplainDialog from './ExplainDialog.svelte';
  import QueryDetail from './QueryDetail.svelte';

  let { onconnection }: { onconnection: (connection: number) => void } = $props();

  const ranges = [
    { label: 'Last 5 minutes', ms: 5 * 60_000 },
    { label: 'Last 15 minutes', ms: 15 * 60_000 },
    { label: 'Last hour', ms: 60 * 60_000 },
    { label: 'Last 6 hours', ms: 6 * 60 * 60_000 },
    { label: 'Last 24 hours', ms: MAX_SPAN },
  ];

  let listeners = $state<ListenerStatus[]>([]);
  let listener = $state<number>();
  let range = $state(15 * 60_000);
  let user = $state('');
  let application = $state('');
  let tag = $state('');
  let data = $state<Timeline>();
  let prepared: Prepared | undefined;
  let loading = $state(false);
  let view = $state<View>({ start: 0, span: 1, width: 1000, height: 400, scroll: 0 });
  let hover = $state<number>();
  let tip = $state<{ x: number; y: number; text: string }>();
  let selected = $state<QueryRecord>();
  let explaining = $state<QueryRecord>();
  let canvas = $state<HTMLCanvasElement>();
  let box = $state<HTMLDivElement>();
  let colors: Colors | undefined;

  const users = $derived([...new Set(data?.lanes.map((l) => l.user).filter(Boolean))]);
  const apps = $derived([...new Set(data?.lanes.map((l) => l.applicationName).filter(Boolean))]);
  const name = (id: number) => listeners.find((l) => l.id === id)?.name ?? `Listener ${id}`;
  // The window on screen, zoom and pan included.
  const windowTopic = $derived({
    kind: 'timeline' as const,
    listener: listener ?? null,
    fromMs: Math.floor(view.start),
    untilMs: Math.ceil(view.start + view.span),
    lockWait: null,
  });
  const waited = $derived(
    selected !== undefined && (data?.waits ?? []).some((w) => w.query === selected?.id),
  );

  async function load() {
    loading = true;
    const now = Date.now();
    const filter: TimelineFilter = {
      listener,
      fromMs: now - range,
      toMs: now,
      user: user || undefined,
      application: application || undefined,
      tag: tag || undefined,
    };
    const t = await api.timeline(filter);
    data = t;
    prepared = prepare(t);
    view = { ...view, start: filter.fromMs, span: range, scroll: 0 };
    loading = false;
  }

  function readColors(): Colors {
    const css = getComputedStyle(document.documentElement);
    const v = (n: string, f: string) => css.getPropertyValue(n).trim() || f;
    return {
      bg: v('--bg', '#0e1a12'),
      side: v('--side', '#0a130d'),
      rule: v('--rule', '#24402c'),
      text: v('--text', '#d6efd6'),
      muted: v('--muted', '#8fb293'),
      phosphor: v('--phosphor', '#8be28b'),
      amber: v('--amber', '#f0c24b'),
      red: v('--red', '#ff8f87'),
    };
  }

  // Redraw once per animation frame, whatever changed.
  let frame = 0;
  function schedule() {
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      const ctx = canvas?.getContext('2d');
      if (!ctx || !canvas || !prepared) return;
      const dpr = window.devicePixelRatio || 1;
      const w = Math.round(view.width * dpr);
      const h = Math.round(view.height * dpr);
      if (canvas.width !== w || canvas.height !== h) {
        canvas.width = w;
        canvas.height = h;
      }
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      colors ??= readColors();
      draw(ctx, prepared, view, colors, hover);
    });
  }
  $effect(() => {
    void [view, hover, data];
    schedule();
  });

  const point = (e: MouseEvent) => {
    const r = canvas?.getBoundingClientRect();
    return { x: e.clientX - (r?.left ?? 0), y: e.clientY - (r?.top ?? 0) };
  };

  function wheel(e: WheelEvent) {
    if (!data) return;
    e.preventDefault();
    const { x } = point(e);
    if (e.ctrlKey || e.metaKey) {
      view = zoom(view, Math.exp(-e.deltaY / 200), x);
    } else {
      view = pan(view, -e.deltaX, e.deltaY, data.lanes.length);
    }
  }

  let drag: { x: number; y: number; moved: boolean } | undefined;
  function down(e: PointerEvent) {
    drag = { x: e.clientX, y: e.clientY, moved: false };
    canvas?.setPointerCapture?.(e.pointerId);
  }
  function move(e: PointerEvent) {
    if (!data || !prepared) return;
    if (drag) {
      const dx = e.clientX - drag.x;
      const dy = e.clientY - drag.y;
      if (drag.moved || Math.abs(dx) + Math.abs(dy) > 3) {
        drag = { x: e.clientX, y: e.clientY, moved: true };
        view = pan(view, dx, -dy, data.lanes.length);
        tip = undefined;
        return;
      }
    }
    const { x, y } = point(e);
    hover = hit(prepared, view, x, y);
    tip = describe(x, y);
  }
  async function up(e: PointerEvent) {
    const moved = drag?.moved;
    drag = undefined;
    if (moved || !prepared || !data) return;
    const { x, y } = point(e);
    const i = hit(prepared, view, x, y);
    const marker = markerAt(data, view, x, y);
    const id =
      i !== undefined
        ? data.queries.id[i]
        : marker !== undefined
          ? data.markers[marker].query
          : undefined;
    if (id !== undefined) await open(id);
  }

  async function open(id: number) {
    const [query] = await api.queries({ after: id - 1, before: id + 1, limit: 1 });
    selected = query;
  }

  function describe(x: number, y: number) {
    if (!data || !prepared) return undefined;
    if (hover !== undefined) {
      const q = data.queries;
      const parts = [
        `${data.kinds[q.kind[hover]].toUpperCase() || 'Query'} at ${formatTime(q.startedAtMs[hover])}`,
        formatDuration(q.durationUs[hover]),
      ];
      if (q.error[hover]) parts.push('failed');
      if (q.issues[hover]) parts.push(`${q.issues[hover]} issue${q.issues[hover] > 1 ? 's' : ''}`);
      return { x, y, text: parts.join(' · ') };
    }
    const m = markerAt(data, view, x, y);
    if (m !== undefined) {
      const marker = data.markers[m];
      const title =
        marker.kind === 'plan'
          ? 'Plan recorded'
          : marker.kind === 'worse_plan'
            ? 'Plan got worse'
            : (ruleTitle[marker.kind as Rule] ?? marker.kind);
      return {
        x,
        y,
        text: `${title} at ${formatTime(marker.atMs)}: ${marker.detail.split('\n')[0]}`,
      };
    }
    return undefined;
  }

  function key(e: KeyboardEvent) {
    if (!data) return;
    const step = (view.width - LABEL_W) / 5;
    const moves: Record<string, () => View> = {
      ArrowLeft: () => pan(view, step, 0, data!.lanes.length),
      ArrowRight: () => pan(view, -step, 0, data!.lanes.length),
      ArrowUp: () => pan(view, 0, -66, data!.lanes.length),
      ArrowDown: () => pan(view, 0, 66, data!.lanes.length),
      '+': () => zoom(view, 2, LABEL_W + (view.width - LABEL_W) / 2),
      '=': () => zoom(view, 2, LABEL_W + (view.width - LABEL_W) / 2),
      '-': () => zoom(view, 0.5, LABEL_W + (view.width - LABEL_W) / 2),
    };
    const next = moves[e.key];
    if (next) {
      e.preventDefault();
      view = next();
    }
  }

  function zoomBy(factor: number) {
    view = zoom(view, factor, LABEL_W + (view.width - LABEL_W) / 2);
  }

  function fit() {
    view = { ...view, start: Date.now() - range, span: range };
  }

  let observer: ResizeObserver | undefined;
  onMount(async () => {
    listeners = await api.listeners();
    if (box && typeof ResizeObserver !== 'undefined') {
      observer = new ResizeObserver(([entry]) => {
        const { width, height } = entry.contentRect;
        if (width && height) view = { ...view, width, height };
      });
      observer.observe(box);
    }
  });
  onDestroy(() => {
    observer?.disconnect();
    if (frame) cancelAnimationFrame(frame);
  });
  $effect(() => {
    void [listener, range];
    void load();
  });
</script>

<header>
  <div>
    <h1>Timeline</h1>
    <p class="muted">
      What each connection did and when. Drag to pan, Ctrl or ⌘ and scroll to zoom.
    </p>
  </div>
  <div class="filters">
    <select aria-label="Listener" bind:value={listener}>
      <option value={undefined}>All listeners</option>
      {#each listeners as l (l.id)}
        <option value={l.id}>{l.name}</option>
      {/each}
    </select>
    <select aria-label="Time range" bind:value={range}>
      {#each ranges as r (r.label)}
        <option value={r.ms}>{r.label}</option>
      {/each}
    </select>
    <input
      aria-label="User"
      placeholder="User"
      list="timeline-users"
      bind:value={user}
      onchange={load}
    />
    <datalist id="timeline-users">
      {#each users as u (u)}<option value={u}></option>{/each}
    </datalist>
    <input
      aria-label="Application"
      placeholder="Application"
      list="timeline-apps"
      bind:value={application}
      onchange={load}
    />
    <datalist id="timeline-apps">
      {#each apps as a (a)}<option value={a}></option>{/each}
    </datalist>
    <input aria-label="Tag" placeholder="Tag, key=value" bind:value={tag} onchange={load} />
  </div>
</header>

<div class="toolbar">
  <button class="small" onclick={() => zoomBy(2)}>Zoom in</button>
  <button class="small" onclick={() => zoomBy(0.5)}>Zoom out</button>
  <button class="small" onclick={fit}>Fit range</button>
  <button class="small" onclick={load} disabled={loading}>Reload</button>
  {#if data && data.queries.id.length}
    <AskAiButton label="Ask AI about this window" request={{ topic: windowTopic }} />
  {/if}
  <span class="legend">
    <span><i style:background="var(--phosphor)"></i>Read</span>
    <span><i style:background="var(--amber)"></i>Write</span>
    <span><i style:background="var(--muted)"></i>Transaction control</span>
    <span><i style:background="var(--red)"></i>Error or lock wait</span>
    <span><i class="txn"></i>In a transaction</span>
  </span>
  {#if data}
    <span class="muted count" role="status">
      {formatCount(data.queries.id.length)} queries on {formatCount(data.lanes.length)} connections{data.truncated
        ? ', showing the newest only'
        : ''}
    </span>
  {/if}
</div>

<div class="body">
  <div class="plot" bind:this={box}>
    {#if data && data.lanes.length === 0}
      <section class="panel empty">
        <h2>No connections</h2>
        <p class="muted">No captured connection was open in this range.</p>
      </section>
    {/if}
    <canvas
      bind:this={canvas}
      style:width="{view.width}px"
      style:height="{view.height}px"
      aria-label="Timeline of {data?.lanes.length ?? 0} connections"
      tabindex="0"
      onkeydown={key}
      onwheel={wheel}
      onpointerdown={down}
      onpointermove={move}
      onpointerup={up}
      onpointerleave={() => {
        hover = undefined;
        tip = undefined;
      }}
    ></canvas>
    {#if tip}
      <div class="tip mono" style:left="{tip.x + 12}px" style:top="{tip.y + 12}px">{tip.text}</div>
    {/if}
  </div>
  {#if selected}
    <aside>
      <div class="close">
        {#if waited && selected}
          <AskAiButton
            label="Ask AI about this lock wait"
            request={{ topic: { ...windowTopic, lockWait: selected.id } }}
          />
        {/if}
        <button class="small" onclick={() => (selected = undefined)}>Close</button>
      </div>
      <QueryDetail
        query={selected}
        listenerName={name(selected.listener)}
        engine={listeners.find((l) => l.id === selected?.listener)?.engine}
        onconnection={(id) => onconnection(id)}
        onexplain={() => (explaining = selected)}
        ontag={(t) => {
          tag = t;
          void load();
        }}
      />
    </aside>
  {/if}
</div>

{#if explaining}
  <ExplainDialog
    query={explaining}
    listenerName={name(explaining.listener)}
    onclose={() => (explaining = undefined)}
  />
{/if}

<style>
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 16px 24px;
    border-bottom: 1px solid var(--rule);
  }

  header p {
    margin: 4px 0 0;
  }

  .filters,
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .filters input {
    width: 130px;
  }

  .toolbar {
    padding: 8px 24px;
    border-bottom: 1px solid var(--rule);
  }

  .legend {
    display: flex;
    gap: 12px;
    margin-left: 8px;
    font-size: 12px;
  }

  .legend i {
    display: inline-block;
    width: 10px;
    height: 10px;
    margin-right: 5px;
    vertical-align: -1px;
  }

  .legend i.txn {
    border: 1px solid var(--amber);
    background: color-mix(in srgb, var(--amber) 18%, transparent);
  }

  .count {
    margin-left: auto;
    font-size: 12px;
  }

  .body {
    display: flex;
    flex: 1;
    min-height: 0;
    height: calc(100% - 130px);
  }

  .plot {
    position: relative;
    flex: 1;
    min-width: 0;
    overflow: hidden;
  }

  canvas {
    display: block;
    touch-action: none;
    cursor: grab;
  }

  .empty {
    position: absolute;
    top: 60px;
    left: 200px;
    padding: 24px;
  }

  .tip {
    position: absolute;
    z-index: 2;
    max-width: 480px;
    padding: 4px 8px;
    border: 1px solid var(--rule);
    background: var(--side);
    font-size: 12px;
    pointer-events: none;
  }

  aside {
    width: min(520px, 45%);
    overflow-y: auto;
    border-left: 1px solid var(--rule);
  }

  .close {
    display: flex;
    justify-content: flex-end;
    padding: 8px 12px 0;
  }
</style>
