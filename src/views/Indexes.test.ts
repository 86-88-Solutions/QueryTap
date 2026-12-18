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
