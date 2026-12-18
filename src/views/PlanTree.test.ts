import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import type { Plan, PlanNode } from '../lib/api';
import PlanTree from './PlanTree.svelte';

const node = (kind: string, children: PlanNode[] = []): PlanNode => ({
  kind,
  relation: null,
  details: [],
  totalCost: 1,
  rows: 1,
  actualMs: null,
  actualRows: null,
  loops: null,
  children,
});

const plan: Plan = {
  analyzed: false,
  planningMs: null,
  executionMs: null,
  root: node('Sort', [node('Hash Join', [node('Seq Scan'), node('Hash')])]),
  findings: [
    { kind: 'hash_batches', detail: 'Hash split into 64 batches.', node: 3 },
    { kind: 'sort_spill', detail: 'Sort spilled to disk.', node: 0 },
  ],
};

test('lists findings, marks their nodes and moves focus to the node', async () => {
  render(PlanTree, { plan });
  const list = screen.getByRole('list', { name: 'Plan findings' });
  expect(list.textContent).toContain('Hash split into 64 batches.');
  const pill = screen.getByTitle('Hash split into 64 batches.');
  expect(pill.closest('li')?.querySelector('.kind')?.textContent).toBe('Hash');
  await fireEvent.click(screen.getByRole('button', { name: 'Hash split into batches' }));
  expect(document.activeElement).toBe(pill.closest('li'));
});

test('a plan saved before findings existed shows only the tree', () => {
  render(PlanTree, { plan: { ...plan, findings: undefined } });
  expect(screen.queryByRole('list', { name: 'Plan findings' })).toBeNull();
  expect(screen.getByText('Hash')).toBeTruthy();
});
