import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import type { QueryRecord } from '../lib/api';
import QueryDetail from './QueryDetail.svelte';

const detail = [
  'Waited 4.3 s for a ShareLock lock on orders.',
  'Waiting: update orders set a = 2',
  'Blocking (backend 20): update orders set a = 1',
  'Blocking session: connection #7',
].join('\n');

const query = (text: string): QueryRecord => ({
  id: 3,
  listener: 1,
  connection: 9,
  startedAtMs: 1_000,
  durationUs: 4_300_000,
  sql: 'update orders set a = 2',
  params: [],
  rows: null,
  response: null,
  command: null,
  error: null,
  protocol: 'simple',
  fingerprint: 'f',
  issues: [{ rule: 'blocked_by_lock', detail: text }],
  tags: [],
});

function show(text: string, onconnection = vi.fn()) {
  mockIPC(() => null);
  render(QueryDetail, {
    query: query(text),
    listenerName: 'dev',
    onconnection,
    onexplain: vi.fn(),
    ontag: vi.fn(),
  });
  return onconnection;
}

test('shows the waiting and blocking queries and opens the blocking session', async () => {
  const onconnection = show(detail);
  expect(screen.getByText('Blocked by another session')).toBeTruthy();
  expect(screen.getByText(/Blocking \(backend 20\): update orders set a = 1/)).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: /blocking session's queries/ }));
  expect(onconnection).toHaveBeenCalledWith(7);
});

test('has no link when the blocker is not a captured connection', () => {
  show(detail.split('\n').slice(0, 3).join('\n'));
  expect(screen.queryByRole('button', { name: /blocking session's queries/ })).toBeNull();
});
