import { emit } from '@tauri-apps/api/event';
import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import { session } from '../lib/api/transport.svelte';
import Replay from './Replay.svelte';

const listeners = [
  { id: 1, name: 'Primary', engine: 'postgres', upstreamHost: 'db', upstreamPort: 5432 },
  { id: 2, name: 'Staging', engine: 'postgres', upstreamHost: 'stage', upstreamPort: 5432 },
  { id: 3, name: 'Shop', engine: 'mysql', upstreamHost: 'my', upstreamPort: 3306 },
];

const report = {
  statements: 12,
  replayed: 9,
  skipped: 3,
  cancelled: false,
  elapsedMs: 40,
  shapes: [
    {
      fingerprint: 'select * from orders where customer_id = $1',
      calls: 8,
      beforeUs: 80_000,
      afterUs: 8_000,
      errorsBefore: 0,
      errorsAfter: 0,
      rowDifferences: 0,
    },
    {
      fingerprint: 'select now()',
      calls: 1,
      beforeUs: 100,
      afterUs: 300,
      errorsBefore: 0,
      errorsAfter: 1,
      rowDifferences: 0,
      firstError: 'boom',
    },
  ],
  skips: [{ fingerprint: 'update orders set total = $1', reason: 'writes', count: 3 }],
};

function mock(calls: { cmd: string; args: unknown }[]) {
  let started = false;
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    if (cmd === 'listeners') return listeners;
    if (cmd === 'explain_login') return { user: 'app', database: 'shop' };
    if (cmd === 'replay_preview')
      return {
        statements: 12,
        connections: 2,
        truncated: false,
        masked: 0,
        noParameters: 0,
        writes: 3,
        copy: 0,
      };
    if (cmd === 'replay_start') {
      started = true;
      return null;
    }
    if (cmd === 'replay_status')
      return started
        ? { running: false, done: 9, total: 9, truncated: false, report, error: null }
        : { running: false, done: 0, total: 0, truncated: false, report: null, error: null };
  });
}

test('replays a connection read-only and shows faster and slower shapes', async () => {
  const calls: { cmd: string; args: unknown }[] = [];
  mock(calls);
  render(Replay, { initial: { listener: 1, connection: 7 } });
  expect(await screen.findByText(/12 statements from 2/)).toBeTruthy();
  expect(screen.getByRole('status').textContent).toContain('3 that write');
  // Only listeners of the same engine can be the target.
  const target = screen.getByLabelText('Target listener') as HTMLSelectElement;
  expect([...target.options].map((o) => o.textContent)).toEqual([
    'Primary (db:5432)',
    'Staging (stage:5432)',
  ]);
  await waitFor(() =>
    expect((screen.getByLabelText('User') as HTMLInputElement).value).toBe('app'),
  );
  await fireEvent.input(screen.getByLabelText('Password'), { target: { value: 'pw' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Replay' }));

  const start = calls.find((c) => c.cmd === 'replay_start');
  expect((start?.args as { password: string }).password).toBe('pw');
  expect((start?.args as { request: Record<string, unknown> }).request).toMatchObject({
    listener: 1,
    target: 1,
    connection: 7,
    user: 'app',
    database: 'shop',
    pace: 'original',
    disposable: false,
  });
  expect(await screen.findByText(/Replayed 9 of 12 statements/)).toBeTruthy();
  expect(screen.getByText('-90%').className).toContain('faster');
  expect(screen.getByText('+200%').className).toContain('slower');
  expect(
    screen.getByText('Writes data or calls a procedure, and the target is not disposable'),
  ).toBeTruthy();
});

test('a disposable target warns that writes run for real', async () => {
  mock([]);
  render(Replay, { initial: { listener: 1 } });
  await fireEvent.click(await screen.findByLabelText(/This target is disposable/));
  expect(screen.getByText(/Writes run for real/)).toBeTruthy();
});

test('shows progress from events, from the server in Remote mode only', async () => {
  mockIPC(
    (cmd) => {
      if (cmd === 'listeners') return listeners;
      if (cmd === 'replay_status')
        return { running: false, done: 0, total: 0, truncated: false, report: null, error: null };
    },
    { shouldMockEvents: true },
  );
  render(Replay, { initial: { listener: 1 } });
  await screen.findByRole('option', { name: 'Primary' });
  const progress = (startedBy?: string) => ({
    running: true,
    done: 3,
    total: 10,
    truncated: false,
    report: null,
    error: null,
    startedBy,
    target: 'orders (db:5432)',
    startedAtMs: 0,
  });
  // A status from the other mode is ignored.
  await emit('replay', progress(session.remote ? undefined : 'ana'));
  await new Promise((r) => setTimeout(r, 20));
  expect(screen.queryByLabelText('Replay progress')).toBeNull();
  await emit('replay', progress(session.remote ? 'ana' : undefined));
  expect(await screen.findByLabelText('Replay progress')).toBeTruthy();
  if (session.remote) expect(screen.getByText(/Last run: ana/)).toBeTruthy();
});
