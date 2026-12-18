import { expect, test } from 'vitest';
import type { Timeline } from './api';
import { LABEL_W, LANES_Y, LANE_H, hit, msAt, pan, prepare, tickStep, xOf, zoom } from './timeline';

const lane = (connection: number) => ({
  connection,
  listener: 1,
  client: '127.0.0.1:5000',
  user: 'app',
  database: 'shop',
  applicationName: null,
  openedAtMs: 0,
  closedAtMs: null,
});

const timeline: Timeline = {
  lanes: [lane(4), lane(9)],
  kinds: ['select'],
  queries: {
    id: [1, 2, 3],
    connection: [4, 9, 9],
    startedAtMs: [1_000, 1_000, 5_000],
    durationUs: [2_000_000, 10, 500_000],
    kind: [0, 0, 0],
    error: [false, false, false],
    issues: [0, 0, 1],
  },
  transactions: [],
  waits: [],
  markers: [],
  truncated: false,
};

// 1,000 px of plot for 10 s: 10 ms per px.
const view = { start: 0, span: 10_000, width: LABEL_W + 1_000, height: 400, scroll: 0 };

test('maps time to pixels and back', () => {
  expect(xOf(view, 0)).toBe(LABEL_W);
  expect(xOf(view, 5_000)).toBe(LABEL_W + 500);
  expect(msAt(view, LABEL_W + 250)).toBe(2_500);
});

test('finds the bar under a point, with a few pixels of slack for short bars', () => {
  const p = prepare(timeline);
  const row = (l: number) => LANES_Y + l * LANE_H + LANE_H / 2;
  expect(hit(p, view, LABEL_W + 200, row(0))).toBe(0);
  expect(hit(p, view, LABEL_W + 101, row(1))).toBe(1);
  expect(hit(p, view, LABEL_W + 530, row(1))).toBe(2);
  expect(hit(p, view, LABEL_W + 300, row(1))).toBeUndefined();
  expect(hit(p, view, 20, row(0))).toBeUndefined();
});

test('zooms around the cursor and pans within the lanes', () => {
  const zoomed = zoom(view, 10, LABEL_W + 500);
  expect(zoomed.span).toBe(1_000);
  expect(msAt(zoomed, LABEL_W + 500)).toBeCloseTo(5_000);
  expect(zoom(view, 1e9, LABEL_W).span).toBe(1);
  const moved = pan(view, 100, 50, 2);
  expect(moved.start).toBe(-1_000);
  // Two lanes fit, so there is nothing to scroll.
  expect(moved.scroll).toBe(0);
  expect(pan(view, 0, 500, 100).scroll).toBe(500);
});

test('picks a readable tick step from hours down to milliseconds', () => {
  expect(tickStep(view)).toBe(2_000);
  expect(tickStep({ ...view, span: 20 })).toBe(5);
  expect(tickStep({ ...view, span: 24 * 60 * 60_000 })).toBe(21_600_000);
});
