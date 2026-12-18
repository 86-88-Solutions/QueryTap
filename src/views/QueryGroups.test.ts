import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen, within } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import type { QueryStats } from '../lib/api';
import QueryGroups from './QueryGroups.svelte';

const stat = (fingerprint: string, over: Partial<QueryStats>): QueryStats => ({
  fingerprint,
  calls: 1,
  totalUs: 1000,
  meanUs: 1000,
  p95Us: 1000,
  maxUs: 1000,
  rows: 1,
  errors: 0,
  lastSeenMs: 0,
  ...over,
});
const stats = [
  stat('select * from a', { calls: 5, totalUs: 9000 }),
  stat('select * from b', { calls: 50, totalUs: 2000, errors: 3 }),
];

const point = (calls: number) => ({ calls, totalUs: calls * 100, p95Us: 100 });
const trends = {
  fromMs: 0,
  bucketMs: 3_600_000,
  shapes: [{ fingerprint: 'select * from a', points: [point(1), point(0), point(4)] }],
};
const changes = [
  {
    fingerprint: 'select * from a',
    before: stat('select * from a', { calls: 10, meanUs: 100, p95Us: 100 }),
    after: stat('select * from a', { calls: 10, meanUs: 500, p95Us: 600 }),
    extraUs: 4000,
  },
  {
    fingerprint: 'select * from c',
    before: null,
    after: stat('select * from c', {}),
    extraUs: 1000,
  },
  {
    fingerprint: 'select * from b',
    before: stat('select * from b', {}),
    after: null,
    extraUs: -1000,
  },
];
const tags = [
  {
    value: '/orders',
    calls: 3,
    totalUs: 450,
    meanUs: 150,
    p95Us: 300,
    maxUs: 300,
    errors: 0,
    shapes: 2,
    lastSeenMs: 0,
  },
];

function mock(calls: { cmd: string; args: unknown }[] = []) {
  mockIPC(
    (cmd, args) => {
      calls.push({ cmd, args });
      if (cmd === 'query_stats') return stats;
      if (cmd === 'query_trends') return trends;
      if (cmd === 'compare_stats') return changes;
      if (cmd === 'tag_keys') return ['route'];
      if (cmd === 'tag_stats') return tags;
      if (cmd === 'listeners') return [{ id: 1, name: 'Primary' }];
      if (cmd === 'queries') return [{ id: 7, listener: 1, sql: 'select 1', params: [] }];
      if (cmd === 'inline_params') return 'select 1';
      return undefined;
    },
    { shouldMockEvents: true },
  );
}

const shapes = () =>
  screen
    .getAllByRole('row')
    .slice(1)
    .map((r) => within(r).getAllByRole('cell')[0].textContent);

test('lists shapes by total time and sorts by a column', async () => {
  mock();
  render(QueryGroups, { onshow: vi.fn() });
  await screen.findByText('select * from a');
  expect(shapes()).toEqual(['select * from a', 'select * from b']);
  await fireEvent.click(screen.getByRole('button', { name: 'Calls' }));
  expect(shapes()).toEqual(['select * from b', 'select * from a']);
  await fireEvent.click(screen.getByRole('button', { name: /Calls/ }));
  expect(shapes()).toEqual(['select * from a', 'select * from b']);
});

test('filters by listener and sends the range to the backend', async () => {
  const calls: { cmd: string; args: unknown }[] = [];
  mock(calls);
  render(QueryGroups, { onshow: vi.fn() });
  await screen.findByText('select * from a');
  await screen.findByRole('option', { name: 'Primary' });
  await fireEvent.change(screen.getByLabelText('Listener'), { target: { value: '1' } });
  await fireEvent.change(screen.getByLabelText('Time range'), { target: { value: '900000' } });
  const last = calls.filter((c) => c.cmd === 'query_stats').at(-1)?.args as {
    filter: { listener?: number; fromMs?: number };
  };
  expect(last.filter.listener).toBe(1);
  expect(last.filter.fromMs).toBeGreaterThan(Date.now() - 16 * 60_000);
});

test('opens the matching queries in the log', async () => {
  mock();
  const onshow = vi.fn();
  render(QueryGroups, { onshow });
  await screen.findByText('select * from a');
  await fireEvent.click(screen.getAllByRole('button', { name: 'Show queries' })[0]);
  expect(onshow).toHaveBeenCalledWith('select * from a', undefined);
});

test('opens the latest query of a shape in the Explain editor', async () => {
  mock();
  render(QueryGroups, { onshow: vi.fn() });
  await screen.findByText('select * from a');
  await fireEvent.click(screen.getAllByRole('button', { name: 'Explain' })[0]);
  expect(await screen.findByRole('dialog')).toBeTruthy();
});

test('draws a trend per shape and a larger chart when a shape opens', async () => {
  const calls: { cmd: string; args: unknown }[] = [];
  mock(calls);
  render(QueryGroups, { onshow: vi.fn() });
  await screen.findByText('select * from a');
  expect(screen.getAllByRole('img', { name: /Up to 4 calls/ })).toHaveLength(1);
  await fireEvent.click(screen.getByRole('button', { name: 'select * from a' }));
  expect(await screen.findByRole('img', { name: /Calls and p95 per/ })).toBeTruthy();
  const last = calls.filter((c) => c.cmd === 'query_trends').at(-1)?.args as {
    filter: { fingerprints: string[]; points: number };
  };
  expect(last.filter).toMatchObject({ fingerprints: ['select * from a'], points: 96 });
});

test('compares two ranges with new and gone shapes', async () => {
  const calls: { cmd: string; args: unknown }[] = [];
  mock(calls);
  render(QueryGroups, { onshow: vi.fn() });
  await screen.findByText('select * from a');
  await fireEvent.click(screen.getByRole('button', { name: 'Compare' }));
  await screen.findByText('New');
  expect(screen.getByText('Gone')).toBeTruthy();
  expect(screen.getByText('+400%')).toBeTruthy();
  expect(screen.getByText('+4.0 ms')).toBeTruthy();
  const args = calls.filter((c) => c.cmd === 'compare_stats').at(-1)?.args as {
    before: { fromMs: number; toMs: number };
    after: { fromMs: number; toMs: number };
  };
  // A day against the day before it.
  expect(args.after.fromMs - args.before.fromMs).toBe(24 * 60 * 60_000);

  await fireEvent.change(screen.getByLabelText('Compare with'), { target: { value: 'split' } });
  await fireEvent.input(screen.getByLabelText('Split at'), {
    target: { value: '2026-12-01T12:00' },
  });
  const split = calls.filter((c) => c.cmd === 'compare_stats').at(-1)?.args as {
    before: { toMs: number };
    after: { fromMs: number };
  };
  expect(split.after.fromMs).toBe(new Date('2026-12-01T12:00').getTime());
  expect(split.before.toMs).toBe(split.after.fromMs - 1);
});

test('groups by a request tag', async () => {
  const calls: { cmd: string; args: unknown }[] = [];
  mock(calls);
  render(QueryGroups, { onshow: vi.fn() });
  await screen.findByRole('option', { name: 'By tag: route' });
  await fireEvent.change(screen.getByLabelText('Group by'), { target: { value: 'route' } });
  expect(await screen.findByText('/orders')).toBeTruthy();
  expect(
    calls.some((c) => c.cmd === 'tag_stats' && (c.args as { key: string }).key === 'route'),
  ).toBe(true);
});
