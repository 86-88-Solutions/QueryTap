import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import type { Plan, PlanEntry } from '../lib/api';
import PlanHistory from './PlanHistory.svelte';

const plan = (kind: string, cost: number): Plan => ({
  analyzed: false,
  planningMs: null,
  executionMs: null,
  root: {
    kind,
    relation: 'orders',
    details: [],
    totalCost: cost,
    rows: 1,
    actualMs: null,
    actualRows: null,
    loops: null,
    children: [],
  },
});

const entries: PlanEntry[] = [
  { id: 2, atMs: 2_000_000, cost: 900, worse: true, reason: 'Total cost grew.' },
  { id: 1, atMs: 1_000_000, cost: 10, worse: false, reason: null },
];

test('lists past plans, marks the worse one and compares two side by side', async () => {
  mockIPC((cmd, args) => {
    if (cmd === 'plan_history') return entries;
    if (cmd === 'history_plan') {
      return (args as { id: number }).id === 1 ? plan('Index Scan', 10) : plan('Seq Scan', 900);
    }
  });
  render(PlanHistory, { query: 7 });
  expect(await screen.findByText('Worse')).toBeTruthy();
  expect(screen.getByText('cost 900')).toBeTruthy();
  const boxes = screen.getAllByRole('checkbox');
  await fireEvent.click(boxes[0]);
  await fireEvent.click(boxes[1]);
  expect(await screen.findByText('Index Scan')).toBeTruthy();
  expect(screen.getByText('Seq Scan')).toBeTruthy();
  expect(screen.getByLabelText('Older plan').textContent).toContain('Index Scan');
  expect(screen.getByLabelText('Newer plan').textContent).toContain('Seq Scan');
});

test('shows nothing until there are two plans', async () => {
  mockIPC((cmd) => (cmd === 'plan_history' ? entries.slice(0, 1) : undefined));
  render(PlanHistory, { query: 7 });
  await new Promise((r) => setTimeout(r, 0));
  expect(screen.queryByText('Plan history')).toBeNull();
});
