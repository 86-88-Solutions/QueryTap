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
    response: null,
    command: 'SELECT 1',
    error: null,
    protocol: 'extended',
    fingerprint: sql,
    issues: [],
    tags: [],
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

test('flags issues and filters to one query shape', async () => {
  const filters = backend([
    record(4, 'select * from users where id = 9', {
      fingerprint: 'select * from users where id = ?',
      issues: [
        { rule: 'n_plus_one', detail: 'Ran 12 times on this connection within 1000 ms.' },
        { rule: 'select_star', detail: 'Selects every column with no LIMIT or FETCH.' },
      ],
    }),
  ]);
  render(QueryLog, {
    initial: { rule: 'n_plus_one', fingerprint: 'select * from users where id = ?' },
  });
  expect(await screen.findByText('N+1')).toBeTruthy();
  expect(screen.getByText('SELECT *')).toBeTruthy();
  expect(filters[0]).toMatchObject({
    rule: 'n_plus_one',
    fingerprint: 'select * from users where id = ?',
  });
  await fireEvent.click(screen.getByText('select * from users where id = 9'));
  expect(screen.getByText('Ran 12 times on this connection within 1000 ms.')).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: /N\+1 pattern/ }));
  await waitFor(() => expect(filters.at(-1)?.rule).toBeUndefined());
});

test('copies a query with its parameters inlined from the detail and the context menu', async () => {
  const written: string[] = [];
  Object.assign(navigator, { clipboard: { writeText: async (t: string) => void written.push(t) } });
  mockIPC(
    (cmd, args) => {
      if (cmd === 'listeners') return [{ id: 1, name: 'orders-db' }];
      if (cmd === 'queries')
        return [record(2, 'select * from orders where id = $1', { params: ['42'] })];
      if (cmd === 'inline_params') return (args as { sql: string }).sql.replace('$1', '42');
    },
    { shouldMockEvents: true },
  );
  render(QueryLog);
  const row = await screen.findByText('select * from orders where id = $1');
  await fireEvent.click(row);
  await fireEvent.click(screen.getByRole('button', { name: 'Copy with parameters' }));
  await fireEvent.contextMenu(row);
  await fireEvent.click(
    await screen.findByRole('menuitem', { name: 'Copy query with parameters' }),
  );
  await waitFor(() => expect(written).toHaveLength(2));
  expect(written[1]).toBe('select * from orders where id = 42');
});

test('opens the export dialog from the toolbar', async () => {
  backend([record(1, 'select 1')]);
  render(QueryLog);
  await fireEvent.click(await screen.findByRole('button', { name: 'Export' }));
  expect(screen.getByRole('dialog', { name: 'Export queries' })).toBeTruthy();
});

test('deletes the queries in the view after counting them', async () => {
  let stored = [record(2, 'select card'), record(1, 'select other')];
  const scopes: unknown[] = [];
  mockIPC(
    (cmd, args) => {
      if (cmd === 'listeners') return [{ id: 1, name: 'orders-db' }];
      if (cmd === 'queries') {
        const filter = (args as { filter: QueryFilter }).filter;
        return stored.filter((q) => !filter.text || q.sql.includes(filter.text));
      }
      if (cmd === 'count_deletable') return 1;
      if (cmd === 'delete_captures') {
        scopes.push((args as { scope: unknown }).scope);
        stored = stored.filter((q) => !q.sql.includes('card'));
        return { queries: 1 };
      }
    },
    { shouldMockEvents: true },
  );
  render(QueryLog);
  await screen.findByText('select card');
  await fireEvent.input(screen.getByLabelText('Search SQL'), { target: { value: 'card' } });
  await waitFor(() => expect(screen.queryByText('select other')).toBeNull());
  await fireEvent.click(screen.getByText('Delete…'));
  expect(await screen.findByText(/1 query matches: this view/)).toBeTruthy();
  await fireEvent.click(screen.getByText('Delete 1'));
  expect(await screen.findByText('Deleted 1 query.')).toBeTruthy();
  expect(scopes[0]).toMatchObject({ kind: 'filter', filter: { text: 'card' } });
  await waitFor(() => expect(screen.queryByText('select card')).toBeNull());
});
