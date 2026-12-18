import type { Timeline } from './api';

/** Layout of the timeline canvas, in CSS pixels. */
export const LABEL_W = 180;
export const TOP_H = 24;
export const AXIS_H = 22;
export const LANE_H = 22;
/** Top of the first lane. */
export const LANES_Y = TOP_H + AXIS_H;

/** The visible window: `start` and `span` in ms, `scroll` in pixels down the lanes. */
export type View = { start: number; span: number; width: number; height: number; scroll: number };

/** Smallest and largest visible span: a millisecond up to a day. */
export const MIN_SPAN = 1;
export const MAX_SPAN = 24 * 60 * 60_000;

/** Typed copies of the timeline columns, with each query's lane index. */
export type Prepared = {
  timeline: Timeline;
  lane: Int32Array;
  start: Float64Array;
  end: Float64Array;
  laneOf: Map<number, number>;
  /** The longest query, so a draw can skip queries that ended before the view. */
  longest: number;
};

/** The first query that could still be running at `ms`. Queries are in start order. */
function firstEnding(p: Prepared, ms: number): number {
  let lo = 0;
  let hi = p.start.length;
  const target = ms - p.longest;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (p.start[mid] < target) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

export function prepare(timeline: Timeline): Prepared {
  const laneOf = new Map(timeline.lanes.map((l, i) => [l.connection, i]));
  const q = timeline.queries;
  const n = q.id.length;
  const lane = new Int32Array(n);
  const start = new Float64Array(n);
  const end = new Float64Array(n);
  let longest = 0;
  for (let i = 0; i < n; i++) {
    lane[i] = laneOf.get(q.connection[i]) ?? -1;
    start[i] = q.startedAtMs[i];
    end[i] = q.startedAtMs[i] + q.durationUs[i] / 1000;
    longest = Math.max(longest, end[i] - start[i]);
  }
  return { timeline, lane, start, end, laneOf, longest };
}

/** Pixels per ms across the plot area. */
const scale = (view: View) => (view.width - LABEL_W) / view.span;

export const xOf = (view: View, ms: number) => LABEL_W + (ms - view.start) * scale(view);

export const msAt = (view: View, x: number) => view.start + (x - LABEL_W) / scale(view);

export const laneY = (view: View, lane: number) => LANES_Y + lane * LANE_H - view.scroll;

/** Zooms by `factor` (above 1 zooms in) keeping the time under `x` in place. */
export function zoom(view: View, factor: number, x: number): View {
  const anchor = msAt(view, Math.max(LABEL_W, x));
  const span = Math.min(MAX_SPAN, Math.max(MIN_SPAN, view.span / factor));
  const start = anchor - ((Math.max(LABEL_W, x) - LABEL_W) / (view.width - LABEL_W)) * span;
  return { ...view, span, start };
}

/** Moves the view by pixels: right and down are positive. */
export function pan(view: View, dx: number, dy: number, lanes: number): View {
  const maxScroll = Math.max(0, lanes * LANE_H - (view.height - LANES_Y));
  return {
    ...view,
    start: view.start - dx / scale(view),
    scroll: Math.min(maxScroll, Math.max(0, view.scroll + dy)),
  };
}

/** The index of the query bar under a point, if any. Bars narrower than 3 px count as 3 px. */
export function hit(p: Prepared, view: View, x: number, y: number): number | undefined {
  if (x < LABEL_W || y < LANES_Y) return undefined;
  const lane = Math.floor((y - LANES_Y + view.scroll) / LANE_H);
  const at = msAt(view, x);
  const slop = 1.5 / scale(view);
  let found: number | undefined;
  for (let i = 0; i < p.lane.length; i++) {
    if (p.lane[i] !== lane) continue;
    if (p.start[i] - slop <= at && at <= Math.max(p.end[i], p.start[i]) + slop) found = i;
  }
  return found;
}

/** A readable step for the time axis: about one label per 120 px. */
export function tickStep(view: View): number {
  const want = (view.span / (view.width - LABEL_W)) * 120;
  const steps = [
    1, 2, 5, 10, 20, 50, 100, 200, 500, 1_000, 2_000, 5_000, 10_000, 15_000, 30_000, 60_000,
    120_000, 300_000, 600_000, 900_000, 1_800_000, 3_600_000, 7_200_000, 21_600_000,
  ];
  return steps.find((s) => s >= want) ?? 43_200_000;
}

const pad = (n: number, w = 2) => String(n).padStart(w, '0');

export function tickLabel(ms: number, step: number): string {
  const d = new Date(ms);
  const hm = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  if (step >= 60_000) return hm;
  if (step >= 1_000) return `${hm}:${pad(d.getSeconds())}`;
  return `${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`;
}

export type Colors = {
  bg: string;
  rule: string;
  text: string;
  muted: string;
  phosphor: string;
  amber: string;
  red: string;
  side: string;
};

/** Bar color per statement kind. */
export function kindColor(kind: string, c: Colors): string {
  switch (kind) {
    case 'select':
    case 'show':
      return c.phosphor;
    case 'insert':
    case 'update':
    case 'delete':
    case 'merge':
    case 'copy':
      return c.amber;
    case 'begin':
    case 'commit':
    case 'rollback':
    case 'savepoint':
    case 'release':
      return c.muted;
    default:
      return c.text;
  }
}

/** Draws the whole timeline. `ctx` is already scaled for the device pixel ratio. */
export function draw(
  ctx: CanvasRenderingContext2D,
  p: Prepared,
  view: View,
  c: Colors,
  hover?: number,
) {
  const { width, height } = view;
  const t = p.timeline;
  ctx.clearRect(0, 0, width, height);
  ctx.fillStyle = c.bg;
  ctx.fillRect(0, 0, width, height);
  const left = view.start;
  const right = view.start + view.span;
  const first = Math.max(0, Math.floor(view.scroll / LANE_H));
  const last = Math.min(t.lanes.length - 1, Math.ceil((view.scroll + height - LANES_Y) / LANE_H));

  // Plot area clip: lanes and their contents.
  ctx.save();
  ctx.beginPath();
  ctx.rect(LABEL_W, LANES_Y, width - LABEL_W, height - LANES_Y);
  ctx.clip();

  for (let l = first; l <= last; l++) {
    if (l % 2) {
      ctx.fillStyle = c.side;
      ctx.fillRect(LABEL_W, laneY(view, l), width - LABEL_W, LANE_H);
    }
  }

  // Transactions: a shaded band from BEGIN to COMMIT; gaps between bars are idle time.
  const bands = [new Path2D(), new Path2D()];
  const brackets = [new Path2D(), new Path2D()];
  for (const tx of t.transactions) {
    const lane = p.laneOf.get(tx.connection);
    if (lane === undefined || lane < first || lane > last) continue;
    const end = tx.endMs ?? right;
    if (end < left || tx.startMs > right) continue;
    const x0 = Math.max(LABEL_W - 2, xOf(view, tx.startMs));
    const x1 = Math.min(width + 2, xOf(view, end));
    const y = laneY(view, lane);
    const k = tx.rolledBack ? 1 : 0;
    bands[k].rect(Math.round(x0), y + 2, Math.max(1, Math.round(x1 - x0)), LANE_H - 4);
    // Brackets as thin filled rects, which draw faster than strokes.
    const b = brackets[k];
    const bx = Math.round(x0);
    b.rect(bx, y + 2, 1, LANE_H - 4);
    b.rect(bx, y + 2, 3, 1);
    b.rect(bx, y + LANE_H - 3, 3, 1);
    if (tx.endMs !== null) {
      const ex = Math.round(x1) - 1;
      b.rect(ex, y + 2, 1, LANE_H - 4);
      b.rect(ex - 2, y + 2, 3, 1);
      b.rect(ex - 2, y + LANE_H - 3, 3, 1);
    }
  }
  ctx.lineWidth = 1;
  [c.amber, c.red].forEach((color, k) => {
    ctx.globalAlpha = 0.18;
    ctx.fillStyle = color;
    ctx.fill(bands[k]);
    ctx.globalAlpha = 1;
    ctx.fill(brackets[k]);
  });

  // Query bars. Each color is one path, and bars of a lane that touch on screen merge into one
  // rect, so 100,000 queries cost a few thousand rects at a wide zoom.
  const palette = [c.red, ...t.kinds.map((k) => kindColor(k, c))];
  const runs: number[][] = palette.map(() => []);
  const px = scale(view);
  const lanes = t.lanes.length;
  const runStart = new Float64Array(lanes * palette.length).fill(NaN);
  const runEnd = new Float64Array(lanes * palette.length);
  const flush = (slot: number) => {
    if (Number.isNaN(runStart[slot])) return;
    runs[slot % palette.length].push(
      runStart[slot],
      Math.floor(slot / palette.length),
      runEnd[slot] - runStart[slot],
    );
    runStart[slot] = NaN;
  };
  const issues: [number, number][] = [];
  const from = firstEnding(p, left);
  for (let i = from; i < p.lane.length; i++) {
    if (p.start[i] > right) break;
    const lane = p.lane[i];
    if (lane < first || lane > last || p.end[i] < left) continue;
    const color = t.queries.error[i] ? 0 : t.queries.kind[i] + 1;
    // Whole pixels: sharp edges, and bars a pixel apart merge.
    const x0 = Math.floor(LABEL_W + (p.start[i] - left) * px);
    const x1 = Math.max(x0 + 1, Math.ceil(LABEL_W + (p.end[i] - left) * px));
    const slot = lane * palette.length + color;
    if (!Number.isNaN(runStart[slot]) && x0 <= runEnd[slot]) {
      runEnd[slot] = Math.max(runEnd[slot], x1);
    } else {
      flush(slot);
      runStart[slot] = x0;
      runEnd[slot] = x1;
    }
    if (t.queries.issues[i] > 0) issues.push([x0, laneY(view, lane)]);
  }
  for (let slot = 0; slot < runStart.length; slot++) flush(slot);
  const top = LANES_Y - view.scroll + 5;
  palette.forEach((color, i) => {
    ctx.fillStyle = color;
    const r = runs[i];
    for (let j = 0; j < r.length; j += 3) {
      ctx.fillRect(r[j], top + r[j + 1] * LANE_H, r[j + 2], LANE_H - 10);
    }
  });
  // Issue markers: a small triangle above the bar's start.
  ctx.fillStyle = c.red;
  ctx.beginPath();
  for (const [x, y] of issues) {
    ctx.moveTo(x - 3, y + 1);
    ctx.lineTo(x + 3, y + 1);
    ctx.lineTo(x, y + 5);
    ctx.closePath();
  }
  ctx.fill();

  if (hover !== undefined && p.lane[hover] >= first && p.lane[hover] <= last) {
    const x = xOf(view, p.start[hover]);
    const w = Math.max(3, (p.end[hover] - p.start[hover]) * px);
    ctx.strokeStyle = c.text;
    ctx.strokeRect(x - 1.5, laneY(view, p.lane[hover]) + 3.5, w + 3, LANE_H - 7);
  }

  // Lock waits: a line from the waiting query to the lane that held the lock.
  ctx.strokeStyle = c.red;
  ctx.fillStyle = c.red;
  ctx.lineWidth = 1.5;
  for (const w of t.waits) {
    const from = p.laneOf.get(w.connection);
    const to = p.laneOf.get(w.blockingConnection);
    if (from === undefined || to === undefined || w.endMs < left || w.startMs > right) continue;
    const x = xOf(view, w.startMs);
    const y0 = laneY(view, from) + LANE_H / 2;
    const y1 = laneY(view, to) + LANE_H / 2;
    ctx.beginPath();
    ctx.moveTo(x, y0);
    ctx.lineTo(x, y1);
    ctx.stroke();
    const dir = y1 > y0 ? 1 : -1;
    ctx.beginPath();
    ctx.moveTo(x - 4, y1 - 6 * dir);
    ctx.lineTo(x + 4, y1 - 6 * dir);
    ctx.lineTo(x, y1);
    ctx.fill();
  }
  ctx.restore();

  // Lane labels.
  ctx.save();
  ctx.beginPath();
  ctx.rect(0, LANES_Y, LABEL_W, height - LANES_Y);
  ctx.clip();
  ctx.fillStyle = c.side;
  ctx.fillRect(0, LANES_Y, LABEL_W, height - LANES_Y);
  ctx.font = '11px IBM Plex Mono, ui-monospace, monospace';
  ctx.textBaseline = 'middle';
  for (let l = first; l <= last; l++) {
    const lane = t.lanes[l];
    const who = [lane.user, lane.applicationName].filter(Boolean).join(' · ');
    ctx.fillStyle = c.text;
    ctx.fillText(`#${lane.connection}`, 8, laneY(view, l) + LANE_H / 2);
    ctx.fillStyle = c.muted;
    ctx.fillText(clip(ctx, who || lane.client, LABEL_W - 64), 56, laneY(view, l) + LANE_H / 2);
  }
  ctx.restore();

  // Axis with time labels.
  ctx.fillStyle = c.side;
  ctx.fillRect(0, 0, width, LANES_Y);
  ctx.strokeStyle = c.rule;
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(0, TOP_H + 0.5);
  ctx.lineTo(width, TOP_H + 0.5);
  ctx.moveTo(0, LANES_Y - 0.5);
  ctx.lineTo(width, LANES_Y - 0.5);
  ctx.moveTo(LABEL_W - 0.5, 0);
  ctx.lineTo(LABEL_W - 0.5, height);
  ctx.stroke();
  const step = tickStep(view);
  ctx.font = '11px IBM Plex Mono, ui-monospace, monospace';
  ctx.textBaseline = 'middle';
  ctx.fillStyle = c.muted;
  ctx.globalAlpha = 1;
  for (let ms = Math.ceil(left / step) * step; ms <= right; ms += step) {
    const x = Math.round(xOf(view, ms)) + 0.5;
    ctx.fillText(tickLabel(ms, step), x + 3, TOP_H + AXIS_H / 2);
    ctx.strokeStyle = c.rule;
    ctx.beginPath();
    ctx.moveTo(x, TOP_H);
    ctx.lineTo(x, height);
    ctx.globalAlpha = 0.35;
    ctx.stroke();
    ctx.globalAlpha = 1;
  }
  ctx.fillStyle = c.muted;
  ctx.fillText('Plans and issues', 8, TOP_H / 2);
  ctx.fillText(`${t.lanes.length} connections`, 8, TOP_H + AXIS_H / 2);

  // Top track markers: a diamond for a recorded plan, a tick for an issue.
  for (const m of t.markers) {
    if (m.atMs < left || m.atMs > right) continue;
    const x = xOf(view, m.atMs);
    if (m.kind === 'plan' || m.kind === 'worse_plan') {
      ctx.fillStyle = m.kind === 'worse_plan' ? c.red : c.phosphor;
      ctx.beginPath();
      ctx.moveTo(x, 6);
      ctx.lineTo(x + 5, 12);
      ctx.lineTo(x, 18);
      ctx.lineTo(x - 5, 12);
      ctx.fill();
    } else {
      ctx.fillStyle = c.amber;
      ctx.fillRect(x - 0.5, 8, 1.5, 9);
    }
  }
}

function clip(ctx: CanvasRenderingContext2D, text: string, max: number): string {
  if (ctx.measureText(text).width <= max) return text;
  let s = text;
  while (s.length > 1 && ctx.measureText(`${s}…`).width > max) s = s.slice(0, -1);
  return `${s}…`;
}

/** The top track marker under a point, if any. */
export function markerAt(t: Timeline, view: View, x: number, y: number): number | undefined {
  if (y > TOP_H || x < LABEL_W) return undefined;
  let found: number | undefined;
  let best = 6;
  t.markers.forEach((m, i) => {
    const d = Math.abs(xOf(view, m.atMs) - x);
    if (d < best) {
      best = d;
      found = i;
    }
  });
  return found;
}
