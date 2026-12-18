import { expect, test } from 'vitest';
import type { Plan, PlanNode } from './api';
import { describeFactor, estimateFactor, findingMarks, nodeTimes, planText } from './plan';

const node = (kind: string, actualMs: number | null, children: PlanNode[] = [], extra = {}) => ({
  kind,
  relation: null,
  details: [],
  totalCost: 10,
  rows: 10,
  actualMs,
  actualRows: actualMs === null ? null : 10,
  loops: actualMs === null ? null : 1,
  children,
  ...extra,
});

test('finds self time, the slowest node and the path to it', () => {
  const scan = node('Seq Scan', 7, [], { relation: 'orders' });
  const index = node('Index Scan', 1);
  const join = node('Hash Join', 9, [node('Hash', 7.5, [scan]), index]);
  const plan: Plan = { analyzed: true, planningMs: 0.1, executionMs: 10, root: join };
  const times = nodeTimes(plan);
  expect(times.get(join)?.selfMs).toBeCloseTo(0.5);
  expect(times.get(scan)).toEqual({ selfMs: 7, share: 0.7, hot: true, slowest: true });
  expect(times.get(join.children[0])?.hot).toBe(true);
  expect(times.get(index)?.hot).toBe(false);
  expect(planText(plan)).toContain('-> Seq Scan on orders (cost 10, rows 10, actual rows 10 x 1');
  expect(planText(plan)).toContain('slowest');
});

test('has no times for an estimated plan', () => {
  const plan: Plan = {
    analyzed: false,
    planningMs: null,
    executionMs: null,
    root: node('Result', null),
  };
  expect(nodeTimes(plan).size).toBe(0);
  expect(planText(plan)).toBe('EXPLAIN\n-> Result (cost 10, rows 10)');
});

test('describes how far the row estimate was off', () => {
  expect(estimateFactor(node('Seq Scan', 1, [], { rows: 2, actualRows: 240 }))).toBe(120);
  expect(describeFactor(120)).toBe('120× under');
  expect(describeFactor(0.25)).toBe('4.0× over');
  expect(describeFactor(1.2)).toBe('on target');
});

test('findings map to their nodes and show in the text copy', () => {
  const leaf = (kind: string) => ({
    kind,
    relation: null,
    details: [],
    totalCost: null,
    rows: null,
    actualMs: null,
    actualRows: null,
    loops: null,
    children: [],
  });
  const plan = {
    analyzed: false,
    planningMs: null,
    executionMs: null,
    root: { ...leaf('Sort'), children: [leaf('Seq Scan')] },
    findings: [{ kind: 'filesort' as const, detail: 'Filesort of 5000 rows.', node: 1 }],
  };
  const marks = findingMarks(plan);
  expect(marks.get(plan.root.children[0])?.[0].kind).toBe('filesort');
  expect(planText(plan)).toContain('- Filesort: Filesort of 5000 rows.');
});
