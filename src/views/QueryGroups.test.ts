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

function mock(calls: { cmd: string; args: unknown }[] = []) {
  mockIPC(
    (cmd, args) => {
      calls.push({ cmd, args });
      if (cmd === 'query_stats') return stats;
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
