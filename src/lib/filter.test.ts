import { expect, test } from 'vitest';
import type { QueryRecord } from './api';
import { matches } from './filter';

const q: QueryRecord = {
  id: 10,
  listener: 1,
  connection: 4,
  startedAtMs: 0,
  durationUs: 250_000,
  sql: 'SELECT * FROM orders',
  params: [],
  rows: 3,
  command: 'SELECT 3',
  error: null,
  protocol: 'simple',
};

test('matches every field of the filter', () => {
  expect(matches(q, {})).toBe(true);
  expect(matches(q, { text: 'from ORDERS' })).toBe(true);
  expect(matches(q, { text: 'users' })).toBe(false);
  expect(matches(q, { listener: 2 })).toBe(false);
  expect(matches(q, { connection: 4 })).toBe(true);
  expect(matches(q, { status: 'ok' })).toBe(true);
  expect(matches(q, { status: 'error' })).toBe(false);
  expect(matches(q, { minDurationUs: 300_000 })).toBe(false);
  expect(matches(q, { after: 10 })).toBe(false);
});
