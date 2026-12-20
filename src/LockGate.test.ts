import { emit } from '@tauri-apps/api/event';
import { mockIPC } from '@tauri-apps/api/mocks';
import { createRawSnippet } from 'svelte';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import LockGate from './LockGate.svelte';
import type { LockStatus } from './lib/lock-api';

const children = createRawSnippet(() => ({ render: () => '<p>the app</p>' }));

const locked: LockStatus = {
  locked: true,
  enabled: true,
  osAuth: null,
  retryInMs: 0,
  resetWith: null,
};

/** A backend that refuses every command but the lock screen's while locked, as the app does. */
function backend(start: LockStatus, passphrase = 'correct horse') {
  let status = { ...start };
  const calls: { cmd: string; args: unknown }[] = [];
  const allowed = [
    'lock_status',
    'unlock',
    'unlock_with_os',
    'reset_lock_with_os',
    'wipe_locked_app',
  ];
  mockIPC(
    (cmd, args) => {
      calls.push({ cmd, args });
      if (status.locked && !allowed.includes(cmd)) throw 'QueryTap is locked.';
      if (cmd === 'lock_status') return status;
      if (cmd === 'unlock') {
        if ((args as { passphrase: string }).passphrase !== passphrase) {
          throw 'That passphrase is wrong.';
        }
        status = { ...status, locked: false };
        return null;
      }
      if (cmd === 'unlock_with_os' || cmd === 'reset_lock_with_os') {
        status = { ...status, locked: false };
        return null;
      }
      return null;
    },
    { shouldMockEvents: true },
  );
  const lock = () => (status = { ...status, locked: true });
  return Object.assign(calls, { lock });
}

test('shows the app when the lock is off', async () => {
  backend({ ...locked, locked: false, enabled: false });
  render(LockGate, { children });
  expect(await screen.findByText('the app')).toBeTruthy();
});

test('hides the app until the passphrase unlocks it', async () => {
  const calls = backend(locked);
  render(LockGate, { children });
  await screen.findByRole('heading', { name: 'QueryTap is locked' });
  expect(screen.queryByText('the app')).toBeNull();

  await fireEvent.input(screen.getByLabelText('Passphrase'), { target: { value: 'wrong one' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Unlock' }));
  expect(await screen.findByRole('alert')).toHaveProperty(
    'textContent',
    'That passphrase is wrong.',
  );
  expect(screen.queryByText('the app')).toBeNull();

  await fireEvent.input(screen.getByLabelText('Passphrase'), {
    target: { value: 'correct horse' },
  });
  await fireEvent.click(screen.getByRole('button', { name: 'Unlock' }));
  expect(await screen.findByText('the app')).toBeTruthy();
  expect(calls.filter((c) => c.cmd === 'unlock')).toHaveLength(2);
});

test('locks again when the backend says so', async () => {
  const app = backend({ ...locked, locked: false });
  render(LockGate, { children });
  await screen.findByText('the app');
  // The backend locks on idle, sleep or by hand, then tells the window.
  app.lock();
  await emit('lock-changed');
  await screen.findByRole('heading', { name: 'QueryTap is locked' });
  expect(screen.queryByText('the app')).toBeNull();
});

test('waits out the delay after too many wrong tries', async () => {
  backend({ ...locked, retryInMs: 30_000 });
  render(LockGate, { children });
  expect((await screen.findByRole('status')).textContent).toContain('Try again in 30 s');
  expect(screen.getByRole('button', { name: 'Unlock' })).toHaveProperty('disabled', true);
});

test('offers Touch ID when it is set up', async () => {
  const calls = backend({ ...locked, osAuth: 'Touch ID' });
  render(LockGate, { children });
  await fireEvent.click(await screen.findByRole('button', { name: 'Unlock with Touch ID' }));
  expect(await screen.findByText('the app')).toBeTruthy();
  expect(calls.map((c) => c.cmd)).toContain('unlock_with_os');
});

test('resets a forgotten passphrase with the OS sign-in', async () => {
  const calls = backend({ ...locked, resetWith: 'Windows Hello' });
  render(LockGate, { children });
  await fireEvent.click(await screen.findByRole('button', { name: 'Forgot your passphrase?' }));
  await fireEvent.click(
    screen.getByRole('button', { name: 'Turn the lock off with Windows Hello' }),
  );
  expect(await screen.findByText('the app')).toBeTruthy();
  expect(calls.map((c) => c.cmd)).toContain('reset_lock_with_os');
});

test('wipes all data for a forgotten passphrase without an OS sign-in', async () => {
  const calls = backend(locked);
  render(LockGate, { children });
  await fireEvent.click(await screen.findByRole('button', { name: 'Forgot your passphrase?' }));
  const wipe = screen.getByRole('button', { name: 'Wipe all data' });
  expect(wipe).toHaveProperty('disabled', true);
  await fireEvent.input(screen.getByLabelText(/Type wipe/), { target: { value: 'wipe' } });
  await fireEvent.click(wipe);
  expect(calls.map((c) => c.cmd)).toContain('wipe_locked_app');
});
