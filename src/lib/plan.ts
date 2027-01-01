import type { Plan, PlanFinding, PlanFindingKind, PlanNode } from './api';
import { formatCount, formatDuration } from './format';

/** What the plan view adds to a node of an analyzed plan. */
export type NodeTime = {
  /** Time in this node, without its children. */
  selfMs: number;
  /** Share of the plan's time spent in this node alone, 0 to 1. */
  share: number;
  /** On the path from the root to the slowest node. */
  hot: boolean;
  /** The node with the most time of its own. */
  slowest: boolean;
};

/**
 * Self time per node, the slowest node and the path to it. Node times count their children, so a
 * node's own time is its time minus its children's. Parallel workers and init plans can make that
 * negative; it counts as 0.
 */
export function nodeTimes(plan: Plan): Map<PlanNode, NodeTime> {
  const times = new Map<PlanNode, NodeTime>();
  if (plan.root.actualMs === null) return times;
  const total = plan.executionMs ?? plan.root.actualMs ?? 0;
  const parents = new Map<PlanNode, PlanNode>();
  let slowest: PlanNode | undefined;
  const walk = (node: PlanNode) => {
    const children = node.children.reduce((sum, c) => sum + (c.actualMs ?? 0), 0);
    const selfMs = Math.max(0, (node.actualMs ?? 0) - children);
    times.set(node, {
      selfMs,
      share: total > 0 ? Math.min(1, selfMs / total) : 0,
      hot: false,
      slowest: false,
    });
    if (!slowest || selfMs > (times.get(slowest)?.selfMs ?? 0)) slowest = node;
    for (const child of node.children) {
      parents.set(child, node);
      walk(child);
    }
  };
  walk(plan.root);
  for (let n = slowest; n; n = parents.get(n)) {
    const t = times.get(n);
    if (t) t.hot = true;
  }
  const t = slowest && times.get(slowest);
  if (t && t.selfMs > 0) t.slowest = true;
  return times;
}

/** How far the row estimate was off, as `actual / estimated`, or undefined without actual rows. */
export function estimateFactor(node: PlanNode): number | undefined {
  if (node.actualRows === null || node.rows === null) return undefined;
  return Math.max(node.actualRows, 1) / Math.max(node.rows, 1);
}

/** A factor as "12× under", "3× over" or "on target". */
export function describeFactor(factor: number): string {
  if (factor >= 2) return `${formatFactor(factor)}× under`;
  if (factor <= 0.5) return `${formatFactor(1 / factor)}× over`;
  return 'on target';
}

const formatFactor = (f: number) => (f >= 10 ? formatCount(Math.round(f)) : f.toFixed(1));

export const findingTitle: Record<PlanFindingKind, string> = {
  full_scan: 'Full scan of a big table',
  bad_estimate: 'Rows underestimated',
  sort_spill: 'Sort spilled to disk',
  hash_batches: 'Hash split into batches',
  many_loops: 'Inner side ran many times',
  filter_drops_rows: 'Filter drops most rows',
  workers_not_launched: 'Workers not launched',
  subplan_per_row: 'Subquery runs per row',
  filesort: 'Filesort',
  temporary_table: 'Temporary table',
  join_without_index: 'Join without an index',
  key_lookup: 'Many key lookups',
  tempdb_spill: 'Spilled to tempdb',
  implicit_conversion: 'Implicit conversion',
};

/** The nodes in the order findings count them: root first, then each child in order. */
export function planNodes(plan: Plan): PlanNode[] {
  const out: PlanNode[] = [];
  const walk = (node: PlanNode) => {
    out.push(node);
    node.children.forEach(walk);
  };
  walk(plan.root);
  return out;
}

/** The plan's findings by node. */
export function findingMarks(plan: Plan): Map<PlanNode, PlanFinding[]> {
  const nodes = planNodes(plan);
  const marks = new Map<PlanNode, PlanFinding[]>();
  for (const f of plan.findings ?? []) {
    const node = nodes[f.node];
    if (node) marks.set(node, [...(marks.get(node) ?? []), f]);
  }
  return marks;
}

/** The plan as indented text, one node per line, for pasting into a ticket or chat. */
export function planText(plan: Plan): string {
  const times = nodeTimes(plan);
  const lines: string[] = [];
  const head = [plan.analyzed ? 'EXPLAIN ANALYZE' : 'EXPLAIN'];
  if (plan.planningMs !== null) head.push(`planning ${formatDuration(plan.planningMs * 1000)}`);
  if (plan.executionMs !== null) head.push(`execution ${formatDuration(plan.executionMs * 1000)}`);
  lines.push(head.join(', '));
  const walk = (node: PlanNode, depth: number) => {
    const pad = '  '.repeat(depth);
    const parts = [`${pad}-> ${node.kind}${node.relation ? ` on ${node.relation}` : ''}`];
    const facts = [`cost ${node.totalCost ?? '-'}`, `rows ${formatCount(node.rows ?? 0)}`];
    if (node.actualMs !== null) {
      facts.push(`actual rows ${formatCount(node.actualRows ?? 0)} x ${node.loops ?? 1}`);
      facts.push(`time ${formatDuration(node.actualMs * 1000)}`);
      const t = times.get(node);
      if (t) facts.push(`self ${formatDuration(t.selfMs * 1000)} (${Math.round(t.share * 100)}%)`);
      if (t?.slowest) facts.push('slowest');
    }
    const b = node.buffers;
    if (b) facts.push(`buffers hit ${b.sharedHit} read ${b.sharedRead}`);
    parts.push(` (${facts.join(', ')})`);
    lines.push(parts.join(''));
    for (const d of node.details) lines.push(`${pad}     ${d.label}: ${d.value}`);
    for (const child of node.children) walk(child, depth + 1);
  };
  walk(plan.root, 0);
  const findings = plan.findings ?? [];
  if (findings.length) {
    lines.push('', 'Findings:');
    for (const f of findings) lines.push(`- ${findingTitle[f.kind] ?? f.kind}: ${f.detail}`);
  }
  return lines.join('\n');
}
