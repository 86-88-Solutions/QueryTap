import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import Timeline from './Timeline.svelte';

const timeline = {
  lanes: [
    {
      connection: 4,
      listener: 1,
      client: '127.0.0.1:5000',
      user: 'app',
      database: 'shop',
      applicationName: 'web',
      openedAtMs: 0,
      closedAtMs: null,
    },
  ],
  kinds: ['select'],
  queries: {
    id: [1, 2],
    connection: [4, 4],
    startedAtMs: [1_000, 2_000],
    durationUs: [100, 100],
    kind: [0, 0],
    error: [false, true],
    issues: [0, 1],
  },
  transactions: [],
  waits: [],
  markers: [],
  truncated: true,
};

function mock(calls: { cmd: string; args: unknown }[]) {
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    if (cmd === 'listeners') return [{ id: 1, name: 'Primary' }];
    if (cmd === 'timeline') return timeline;
  });
}

const filters = (calls: { cmd: string; args: unknown }[]) =>
  calls
    .filter((c) => c.cmd === 'timeline')
    .map((c) => (c.args as { filter: Record<string, unknown> }).filter);

test('loads the last 15 minutes and says how much it shows', async () => {
  const calls: { cmd: string; args: unknown }[] = [];
  mock(calls);
  render(Timeline, { onconnection: vi.fn() });
  expect(
    await screen.findByText('2 queries on 1 connections, showing the newest only'),
  ).toBeTruthy();
  const [first] = filters(calls);
  expect((first.toMs as number) - (first.fromMs as number)).toBe(15 * 60_000);
});

test('filters by user, application and tag', async () => {
  const calls: { cmd: string; args: unknown }[] = [];
  mock(calls);
  render(Timeline, { onconnection: vi.fn() });
  await screen.findByRole('status');
  await fireEvent.input(screen.getByLabelText('User'), { target: { value: 'app' } });
  await fireEvent.change(screen.getByLabelText('User'), { target: { value: 'app' } });
  await fireEvent.input(screen.getByLabelText('Tag'), { target: { value: 'route=/a' } });
  await fireEvent.change(screen.getByLabelText('Tag'), { target: { value: 'route=/a' } });
  await waitFor(() =>
    expect(filters(calls).at(-1)).toMatchObject({ user: 'app', tag: 'route=/a' }),
  );
  await fireEvent.change(screen.getByLabelText('Time range'), {
    target: { value: String(60 * 60_000) },
  });
  await waitFor(() => {
    const last = filters(calls).at(-1)!;
    expect((last.toMs as number) - (last.fromMs as number)).toBe(60 * 60_000);
  });
});
