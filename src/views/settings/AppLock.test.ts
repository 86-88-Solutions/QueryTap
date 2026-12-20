import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import AppLock from './AppLock.svelte';
import type { LockSettings } from '../../lib/lock-api';

function backend(start: Partial<LockSettings> = {}) {
  let settings: LockSettings = {
    enabled: false,
    osAuth: false,
    idleMinutes: 15,
    lockOnSleep: true,
    osAuthName: null,
    ...start,
  };
  const calls: { cmd: string; args: Record<string, unknown> }[] = [];
  mockIPC((cmd, args) => {
    calls.push({ cmd, args: args as Record<string, unknown> });
    if (cmd === 'lock_settings') return settings;
    if (cmd === 'enable_lock') settings = { ...settings, enabled: true };
    if (cmd === 'disable_lock') {
      if ((args as { current: string }).current !== 'correct horse') {
        throw 'The current passphrase is wrong.';
      }
      settings = { ...settings, enabled: false };
    }
    return null;
  });
  return calls;
}

async function type(label: string | RegExp, value: string) {
  await fireEvent.input(screen.getByLabelText(label), { target: { value } });
}

test('turns the lock on with a passphrase typed twice', async () => {
  const calls = backend({ osAuthName: 'Touch ID' });
  render(AppLock);
  const turnOn = await screen.findByRole('button', { name: 'Turn on app lock' });
  await type('New passphrase', 'short');
  expect(screen.getByText('Use at least 8 characters.')).toBeTruthy();
  await type('New passphrase', 'correct horse');
  await type('Repeat it', 'correct hors');
  expect(screen.getByText('The two passphrases differ.')).toBeTruthy();
  expect(turnOn).toHaveProperty('disabled', true);
  await type('Repeat it', 'correct horse');
  await fireEvent.click(screen.getByLabelText('Unlock with Touch ID'));
  await fireEvent.click(turnOn);
  expect(await screen.findByText('The app lock is on.')).toBeTruthy();
  expect(calls.find((c) => c.cmd === 'enable_lock')?.args).toEqual({
    passphrase: 'correct horse',
    options: { osAuth: true, idleMinutes: 15, lockOnSleep: true },
  });
  expect(screen.getByRole('button', { name: 'Lock now' })).toBeTruthy();
});

test('saves option changes straight away once the lock is on', async () => {
  const calls = backend({ enabled: true });
  render(AppLock);
  const idle = await screen.findByLabelText(/Lock after/);
  await fireEvent.change(idle, { target: { value: '5' } });
  expect(calls.find((c) => c.cmd === 'set_lock_options')?.args).toEqual({
    options: { osAuth: false, idleMinutes: 5, lockOnSleep: true },
  });
  expect(screen.queryByLabelText(/Unlock with/)).toBeNull();
});

test('needs the current passphrase to turn the lock off', async () => {
  backend({ enabled: true });
  render(AppLock);
  await fireEvent.click(await screen.findByRole('button', { name: 'Turn off…' }));
  await type('Current passphrase', 'wrong');
  await fireEvent.click(screen.getByRole('button', { name: 'Turn off app lock' }));
  expect((await screen.findByRole('alert')).textContent).toBe('The current passphrase is wrong.');
  await type('Current passphrase', 'correct horse');
  await fireEvent.click(screen.getByRole('button', { name: 'Turn off app lock' }));
  expect(await screen.findByText('The app lock is off.')).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Turn on app lock' })).toBeTruthy();
});
