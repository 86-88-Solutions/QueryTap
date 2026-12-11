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
  response: null,
  command: 'SELECT 3',
  error: null,
  protocol: 'simple',
  fingerprint: 'select * from orders',
  issues: [{ rule: 'select_star', detail: '' }],
  tags: [],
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
  expect(matches(q, { issuesOnly: true })).toBe(true);
  expect(matches({ ...q, issues: [] }, { issuesOnly: true })).toBe(false);
  expect(matches(q, { rule: 'select_star' })).toBe(true);
  expect(matches(q, { rule: 'slow_query' })).toBe(false);
  expect(matches(q, { fingerprint: 'select * from orders' })).toBe(true);
  expect(matches(q, { fingerprint: 'select 1' })).toBe(false);
});

test('matches request tags by key or key and value', () => {
  const tagged = { ...q, tags: [{ key: 'route', value: '/orders' }] };
  expect(matches(tagged, { tag: 'route' })).toBe(true);
  expect(matches(tagged, { tag: 'route=/orders' })).toBe(true);
  expect(matches(tagged, { tag: 'route=/users' })).toBe(false);
  expect(matches(tagged, { tag: 'action' })).toBe(false);
  expect(matches(q, { tag: 'route' })).toBe(false);
});
