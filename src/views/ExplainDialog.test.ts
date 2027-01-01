import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import type { Plan, QueryRecord } from '../lib/api';
import ExplainDialog from './ExplainDialog.svelte';

const query: QueryRecord = {
  id: 1,
  listener: 1,
  connection: 7,
  startedAtMs: 0,
  durationUs: 1200,
  sql: 'select * from orders where id = $1',
  params: ['42'],
  rows: 1,
  response: null,
  command: 'SELECT 1',
  error: null,
  protocol: 'extended',
  fingerprint: 'f',
  issues: [],
  tags: [],
};

const node = (kind: string, extra = {}) => ({
  kind,
  relation: null,
  details: [],
  totalCost: 1,
  rows: 1,
  actualMs: null,
  actualRows: null,
  loops: null,
  children: [],
  ...extra,
});

function backend(writes: boolean, plan?: Plan, extra?: (cmd: string, args: unknown) => unknown) {
  const calls: Record<string, unknown>[] = [];
  mockIPC((cmd, args) => {
    const handled = extra?.(cmd, args);
    if (handled !== undefined) return handled;
    if (cmd === 'inline_params') return 'select * from orders where id = 42';
    if (cmd === 'explain_login') return { user: 'app', database: 'shop' };
    if (cmd === 'explain_writes') return writes;
    if (cmd === 'explain_query') {
      calls.push(args as Record<string, unknown>);
      if (!plan) throw 'relation "nope" does not exist';
      return plan;
    }
  });
  return calls;
}

const analyzed: Plan = {
  analyzed: true,
  planningMs: 0.2,
  executionMs: 10,
  root: node('Nested Loop', {
    actualMs: 10,
    actualRows: 2,
    loops: 1,
    children: [
      node('Seq Scan', {
        relation: 'orders',
        rows: 50000,
        actualMs: 8,
        actualRows: 50000,
        loops: 1,
        details: [{ label: 'Filter', value: '(total > 10)' }],
      }),
    ],
  }),
};

test('opens with the inlined query and the captured login, and shows the plan', async () => {
  const calls = backend(false, analyzed);
  render(ExplainDialog, { query, listenerName: 'orders-db', onclose: () => {} });
  await waitFor(() =>
    expect((screen.getByLabelText('Statement') as HTMLTextAreaElement).value).toBe(
      'select * from orders where id = 42',
    ),
  );
  await waitFor(() =>
    expect((screen.getByLabelText('User') as HTMLInputElement).value).toBe('app'),
  );
  expect((screen.getByLabelText('Database') as HTMLInputElement).value).toBe('shop');
  await fireEvent.input(screen.getByLabelText('Password'), { target: { value: 'secret' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Explain analyze' }));
  expect(await screen.findByText('Nested Loop')).toBeTruthy();
  expect(screen.getByText('Full scan of a big table')).toBeTruthy();
  expect(screen.getByText('(total > 10)')).toBeTruthy();
  expect(calls[0]).toMatchObject({
    listener: 1,
    user: 'app',
    database: 'shop',
    password: 'secret',
    analyze: true,
    confirmWrites: false,
  });
});

test('a write needs confirmation before explain analyze', async () => {
  const calls = backend(true, { ...analyzed, analyzed: false });
  render(ExplainDialog, { query, listenerName: 'orders-db', onclose: () => {} });
  expect(await screen.findByText(/may change data/)).toBeTruthy();
  const analyze = screen.getByRole('button', { name: 'Explain analyze' }) as HTMLButtonElement;
  expect(analyze.disabled).toBe(true);
  await fireEvent.click(screen.getByRole('button', { name: 'Explain' }));
  await waitFor(() => expect(calls[0].analyze).toBe(false));
  await fireEvent.click(screen.getByRole('checkbox'));
  expect(analyze.disabled).toBe(false);
  await fireEvent.click(analyze);
  await waitFor(() => expect(calls[1]).toMatchObject({ analyze: true, confirmWrites: true }));
});

test('shows the database error', async () => {
  backend(false);
  render(ExplainDialog, { query, listenerName: 'orders-db', onclose: () => {} });
  await fireEvent.click(await screen.findByRole('button', { name: 'Explain' }));
  expect((await screen.findByRole('alert')).textContent).toContain('does not exist');
});

test('marks the slowest node, sends buffers on PostgreSQL, copies and compares', async () => {
  const past: Plan = { ...analyzed, executionMs: 2, root: node('Index Scan', { actualMs: 2 }) };
  const calls = backend(false, analyzed, (cmd) => {
    if (cmd === 'listeners') return [{ id: 1, name: 'orders-db', engine: 'postgres' }];
    if (cmd === 'plan_history') return [{ id: 9, atMs: 0, cost: 3, worse: false, reason: null }];
    if (cmd === 'history_plan') return past;
  });
  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.assign(navigator, { clipboard: { writeText } });
  render(ExplainDialog, { query, listenerName: 'orders-db', onclose: () => {} });
  await fireEvent.click(await screen.findByRole('checkbox', { name: /Buffers and I\/O timing/ }));
  await waitFor(() =>
    expect((screen.getByLabelText('User') as HTMLInputElement).value).toBe('app'),
  );
  await fireEvent.click(screen.getByRole('button', { name: 'Explain analyze' }));
  expect(await screen.findByText('Slowest node')).toBeTruthy();
  // The scan took 8 of the 10 ms on its own.
  expect(screen.getByText(/self 8\.0 ms · 80%/)).toBeTruthy();
  expect(calls[0]).toMatchObject({ analyze: true, buffers: true });

  await fireEvent.click(screen.getByRole('button', { name: 'Copy as text' }));
  expect(writeText.mock.calls[0][0]).toContain('-> Seq Scan on orders');
  await fireEvent.click(screen.getByRole('button', { name: 'Copy as JSON' }));
  expect(JSON.parse(writeText.mock.calls[1][0])).toEqual(analyzed);

  await fireEvent.change(screen.getByLabelText('Compare with'), { target: { value: '9' } });
  expect(await screen.findByRole('region', { name: 'Past plan' })).toBeTruthy();
  expect(screen.getByText('Index Scan')).toBeTruthy();
});

test('explains on SQL Server', async () => {
  const plan: Plan = {
    analyzed: false,
    planningMs: 1,
    executionMs: null,
    root: node('Clustered Index Scan', { relation: 'orders o', totalCost: 0.417023 }),
    findings: [
      { kind: 'full_scan', detail: 'Full scan of orders o.', node: 0 },
      { kind: 'implicit_conversion', detail: 'Converts a column.', node: 0 },
    ],
  };
  backend(false, plan, (cmd) =>
    cmd === 'listeners' ? [{ id: 1, name: 'shop', engine: 'sqlserver' }] : undefined,
  );
  render(ExplainDialog, { query, listenerName: 'shop', onclose: vi.fn() });
  await screen.findByText(/SHOWPLAN permission/);
  await fireEvent.click(screen.getByRole('button', { name: 'Explain' }));
  await screen.findByText('Clustered Index Scan');
  expect(screen.getAllByText('Full scan of a big table')).toHaveLength(2);
  expect(screen.getAllByText('Implicit conversion')).toHaveLength(2);
  expect(screen.queryByText(/Buffers and I/)).toBeNull();
});
