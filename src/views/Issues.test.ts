import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import type { IssueGroup } from '../lib/api';
import Issues from './Issues.svelte';

const groups: IssueGroup[] = [
  {
    rule: 'n_plus_one',
    fingerprint: 'select * from users where id = ?',
    count: 40,
    lastSeenMs: 0,
    latestQuery: 9,
    detail: 'Ran 12 times in 340 ms on this connection, 48 ms in total.',
    firstQuery: 4,
    lastQuery: 15,
  },
  {
    rule: 'slow_query',
    fingerprint: 'select pg_sleep(?)',
    count: 2,
    lastSeenMs: 0,
    latestQuery: 3,
    detail: 'Took 1000 ms, over the 200 ms limit.',
    firstQuery: null,
    lastQuery: null,
  },
];

test('lists groups, filters by rule and opens the queries', async () => {
  mockIPC((cmd) => (cmd === 'issue_groups' ? groups : undefined), { shouldMockEvents: true });
  const onshow = vi.fn();
  render(Issues, { onshow, onburst: vi.fn() });
  expect(await screen.findByText('select * from users where id = ?')).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: 'Slow query 2' }));
  expect(screen.queryByText('select * from users where id = ?')).toBeNull();
  await fireEvent.click(screen.getByRole('button', { name: 'Show queries' }));
  expect(onshow).toHaveBeenCalledWith(groups[1]);
});

test('shows the burst of an N+1 issue only', async () => {
  mockIPC((cmd) => (cmd === 'issue_groups' ? groups : undefined), { shouldMockEvents: true });
  const onburst = vi.fn();
  render(Issues, { onshow: vi.fn(), onburst });
  await fireEvent.click(await screen.findByRole('button', { name: 'Show burst' }));
  expect(onburst).toHaveBeenCalledWith(groups[0]);
  expect(screen.getAllByRole('button', { name: 'Show burst' })).toHaveLength(1);
});
