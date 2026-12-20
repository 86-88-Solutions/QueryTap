import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import Storage from './Storage.svelte';

const GB = 1024 ** 3;

function backend() {
  const calls: { cmd: string; args: unknown }[] = [];
  let retention = { maxAgeDays: 7, maxBytes: 10 * GB, statsDays: 90 as number | null };
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    if (cmd === 'storage') {
      return {
        path: '/data/app.querytap',
        retention,
        usage: { bytes: 2 * GB, queries: 1234 },
        encrypted: true,
      };
    }
    if (cmd === 'set_retention') {
      retention = (args as { retention: typeof retention }).retention;
      return { queries: 5 };
    }
    if (cmd === 'prune_captures') return { queries: 0 };
    if (cmd === 'change_store_key') return null;
  });
  return calls;
}

test('shows usage against the cap', async () => {
  backend();
  render(Storage);
  expect(await screen.findByText('2.0 GB used of 10 GB, 1,234 queries')).toBeTruthy();
});

test('saves a new retention period', async () => {
  const calls = backend();
  render(Storage);
  const select = await screen.findByLabelText('Keep queries for');
  await fireEvent.change(select, { target: { selectedIndex: 2 } });
  await screen.findByText('Removed 5 old queries.');
  expect(calls).toContainEqual({
    cmd: 'set_retention',
    args: { retention: { maxAgeDays: 30, maxBytes: 10 * GB, statsDays: 90 } },
  });
});

test('saves a new window for hourly stats', async () => {
  const calls = backend();
  render(Storage);
  const select = await screen.findByLabelText('Keep hourly stats for');
  await fireEvent.change(select, { target: { selectedIndex: 3 } });
  await screen.findByText('Removed 5 old queries.');
  expect(calls).toContainEqual({
    cmd: 'set_retention',
    args: { retention: { maxAgeDays: 7, maxBytes: 10 * GB, statsDays: null } },
  });
});

test('asks before deleting all captures', async () => {
  const calls = backend();
  render(Storage);
  await fireEvent.click(await screen.findByText('Delete all captures…'));
  expect(calls.some((c) => c.cmd === 'clear_captures')).toBe(false);
  await fireEvent.click(screen.getByText('Delete all captures'));
  await screen.findByText('Deleted all captures.');
  expect(calls.some((c) => c.cmd === 'clear_captures')).toBe(true);
});

test('shows encryption and changes the key after a confirm', async () => {
  const { session } = await import('../../lib/api');
  session.remote = false;
  const calls = backend();
  render(Storage);
  expect(await screen.findByText('Yes, AES-256')).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: 'Change key…' }));
  expect(calls.some((c) => c.cmd === 'change_store_key')).toBe(false);
  await fireEvent.click(screen.getByRole('button', { name: 'Re-encrypt with a new key' }));
  await screen.findByText('Re-encrypted the store with a new key.');
  expect(calls.some((c) => c.cmd === 'change_store_key')).toBe(true);
});

test('points to the server command in Remote mode', async () => {
  const { session } = await import('../../lib/api');
  session.remote = true;
  backend();
  render(Storage);
  expect(await screen.findByText('querytapd store rekey')).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Change key…' })).toBeNull();
});
