import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import Indexes from './Indexes.svelte';

const advice = {
  schema: null,
  table: 'orders',
  columns: ['status', 'total'],
  sql: 'CREATE INDEX ON orders (status, total);',
  shapes: [
    {
      fingerprint: 'select * from orders where status = ? and total > ?',
      calls: 10,
      totalUs: 900_000,
    },
    { fingerprint: 'select * from orders where status = ?', calls: 5, totalUs: 100_000 },
  ],
  totalUs: 1_000_000,
  overlapping: { name: 'orders_status_idx', columns: ['status'] },
  coveredBy: null,
};

test('lists one merged suggestion per table with the shapes it helps', async () => {
  mockIPC((cmd) => {
    if (cmd === 'listeners') return [{ id: 1, name: 'Primary' }];
    if (cmd === 'index_suggestions')
      return { suggestions: [advice], covered: [advice], checked: true, checkError: null };
  });
  const onshow = vi.fn();
  render(Indexes, { onshow });
  expect(await screen.findByText('CREATE INDEX ON orders (status, total);')).toBeTruthy();
  expect(screen.getByText(/Helps 2\s+query shapes/)).toBeTruthy();
  expect(screen.getByRole('status').textContent).toContain('1 suggestions are hidden');
  expect(screen.getByText('orders_status_idx')).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: advice.shapes[1].fingerprint }));
  expect(onshow).toHaveBeenCalledWith(advice.shapes[1].fingerprint, 1);
});

test('says when existing indexes were not checked', async () => {
  mockIPC((cmd) => {
    if (cmd === 'listeners') return [{ id: 1, name: 'Primary' }];
    if (cmd === 'index_suggestions')
      return { suggestions: [], covered: [], checked: false, checkError: null };
  });
  render(Indexes, { onshow: vi.fn() });
  expect(await screen.findByText('No suggestions')).toBeTruthy();
  expect(screen.getByRole('status').textContent).toContain('Existing indexes were not checked');
});

test('shows the planner cost from HypoPG, or how to install it', async () => {
  const checked = {
    ...advice,
    whatIf: {
      before: 4000,
      after: 120,
      shapes: [
        {
          fingerprint: advice.shapes[0].fingerprint,
          before: 3000,
          after: 100,
          usesIndex: true,
          error: null,
        },
        {
          fingerprint: advice.shapes[1].fingerprint,
          before: null,
          after: null,
          usesIndex: false,
          error: 'syntax error',
        },
      ],
    },
  };
  let state = 'checked';
  mockIPC((cmd) => {
    if (cmd === 'listeners') return [{ id: 1, name: 'Primary' }];
    if (cmd === 'index_suggestions')
      return {
        suggestions: [state === 'checked' ? checked : advice],
        covered: [],
        checked: true,
        checkError: null,
        whatIf: state,
      };
  });
  render(Indexes, { onshow: vi.fn() });
  expect(
    await screen.findByText(/Planner cost with this index: 4,000 → 120 \(-97%\)/),
  ).toBeTruthy();
  expect(screen.getByText(/cost 3,000 → 100/)).toBeTruthy();
  expect(screen.getByText('could not plan')).toBeTruthy();
  expect(screen.queryByRole('note')).toBeNull();

  state = 'unavailable';
  await fireEvent.click(screen.getByRole('button', { name: 'Reload' }));
  expect((await screen.findByRole('note')).textContent).toContain('CREATE EXTENSION hypopg');
  expect(screen.queryByText(/Planner cost/)).toBeNull();
});

test('asks AI about one suggestion by its table and columns', async () => {
  const requests: unknown[] = [];
  mockIPC((cmd, args) => {
    if (cmd === 'listeners') return [{ id: 1, name: 'Primary' }];
    if (cmd === 'index_suggestions')
      return { suggestions: [advice], covered: [], checked: true, checkError: null };
    if (cmd === 'ask_ai_settings') return { configured: true };
    if (cmd === 'ask_ai_preview') {
      requests.push((args as { request: unknown }).request);
      return { system: 's', user: 'Table: orders', body: '{"model":"m"}' };
    }
  });
  render(Indexes, { onshow: vi.fn() });
  const ask = await screen.findByRole('button', { name: 'Ask AI about this index' });
  await vi.waitFor(() => expect(ask).toHaveProperty('disabled', false));
  await fireEvent.click(ask);
  expect(await screen.findByText('Table: orders')).toBeTruthy();
  expect(screen.getByText('{"model":"m"}')).toBeTruthy();
  expect(requests).toEqual([
    {
      topic: {
        kind: 'index',
        listener: 1,
        schema: null,
        table: 'orders',
        columns: ['status', 'total'],
      },
    },
  ]);
});

test('offers to extend an index that lacks only included columns', async () => {
  const sql = 'CREATE INDEX [i] ON [dbo].[orders] ([status]) INCLUDE ([total]);';
  const include = { ...advice, columns: ['Status'], include: ['total'], sql };
  mockIPC((cmd) => {
    if (cmd === 'listeners') return [{ id: 1, name: 'Primary' }];
    if (cmd === 'index_suggestions')
      return { suggestions: [include], covered: [], checked: true, checkError: null };
  });
  render(Indexes, { onshow: vi.fn() });
  expect(await screen.findByText(sql)).toBeTruthy();
  expect(screen.getByText(/Add the included columns to that index instead/)).toBeTruthy();
});
