import { emit } from '@tauri-apps/api/event';
import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import type { QueryFilter, QueryRecord } from '../lib/api';
import QueryLog from './QueryLog.svelte';

function record(id: number, sql: string, extra: Partial<QueryRecord> = {}): QueryRecord {
  return {
    id,
    listener: 1,
    connection: 7,
    startedAtMs: 0,
    durationUs: 1200,
    sql,
    params: [],
    rows: 1,
    command: 'SELECT 1',
    error: null,
    protocol: 'extended',
    ...extra,
  };
}

function backend(stored: QueryRecord[]) {
  const filters: QueryFilter[] = [];
  mockIPC(
    (cmd, args) => {
      if (cmd === 'listeners') return [{ id: 1, name: 'orders-db' }];
      if (cmd === 'queries') {
        const filter = (args as { filter: QueryFilter }).filter;
        filters.push(filter);
        return stored.filter((q) => !filter.text || q.sql.includes(filter.text));
      }
    },
    { shouldMockEvents: true },
  );
  return filters;
}

test('shows stored queries and their detail', async () => {
  backend([
    record(2, 'select * from orders where id = $1', { params: ['42', null] }),
    record(1, 'select * from missing', {
      error: { severity: 'ERROR', code: '42P01', message: 'relation "missing" does not exist' },
      rows: null,
    }),
  ]);
  render(QueryLog);
  await fireEvent.click(await screen.findByText('select * from orders where id = $1'));
  expect(screen.getByText('NULL')).toBeTruthy();
  expect(screen.getByText('42')).toBeTruthy();
  await fireEvent.click(screen.getByText('select * from missing'));
  expect(screen.getByRole('alert').textContent).toContain('relation "missing" does not exist');
});

test('searches by text', async () => {
  const filters = backend([record(2, 'select 2'), record(1, 'update orders set x = 1')]);
  render(QueryLog);
  await screen.findByText('select 2');
  await fireEvent.input(screen.getByLabelText('Search SQL'), { target: { value: 'update' } });
  await waitFor(() => expect(screen.queryByText('select 2')).toBeNull());
  expect(filters.at(-1)?.text).toBe('update');
});

test('adds live queries, but not while paused', async () => {
  backend([]);
  render(QueryLog);
  await screen.findByText(/No queries yet/);
  await new Promise((resolve) => setTimeout(resolve, 10));
  await emit('queries', [record(5, 'select live')]);
  expect(await screen.findByText('select live')).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: 'Pause' }));
  await emit('queries', [record(6, 'select while paused')]);
  expect(screen.queryByText('select while paused')).toBeNull();
});

test('clear hides what is shown and keeps new queries', async () => {
  const filters = backend([record(3, 'select old')]);
  render(QueryLog);
  await screen.findByText('select old');
  await fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
  await waitFor(() => expect(filters.at(-1)?.after).toBe(3));
});
