import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import AutoExplain from './AutoExplain.svelte';

const listener = { id: 3, name: 'Orders DB' };

test('saves the login and sends the password once', async () => {
  const saved: Record<string, unknown>[] = [];
  mockIPC((cmd, args) => {
    if (cmd === 'listeners') return [listener];
    if (cmd === 'auto_explain')
      return { enabled: false, user: '', database: '', analyze: false, hasPassword: false };
    if (cmd === 'set_auto_explain') saved.push(args as Record<string, unknown>);
  });
  render(AutoExplain);
  await fireEvent.click(await screen.findByRole('checkbox', { name: /Run EXPLAIN on slow/ }));
  await fireEvent.input(screen.getByLabelText('User'), { target: { value: 'app' } });
  await fireEvent.input(screen.getByLabelText('Database'), { target: { value: 'orders' } });
  await fireEvent.input(screen.getByLabelText('Password'), { target: { value: 'secret' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(saved).toHaveLength(1));
  expect(saved[0]).toEqual({
    listener: 3,
    config: { enabled: true, user: 'app', database: 'orders', analyze: false },
    password: 'secret',
  });
  expect(await screen.findByText('Saved.')).toBeTruthy();
});

test('keeps the saved password when the field stays empty', async () => {
  let sent: unknown = 'unset';
  mockIPC((cmd, args) => {
    if (cmd === 'listeners') return [listener];
    if (cmd === 'auto_explain')
      return { enabled: true, user: 'app', database: 'orders', analyze: true, hasPassword: true };
    if (cmd === 'set_auto_explain') sent = (args as { password: unknown }).password;
  });
  render(AutoExplain);
  const password = await screen.findByLabelText('Password');
  expect((password as HTMLInputElement).placeholder).toContain('keychain');
  await fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(sent).toBeNull());
});

test('shows why the last lock lookup failed', async () => {
  const lockError = 'Could not look up locks: GRANT VIEW SERVER STATE TO [app];';
  mockIPC((cmd) => {
    if (cmd === 'listeners') return [listener];
    if (cmd === 'auto_explain')
      return { enabled: true, user: 'app', database: '', hasPassword: true, lockError };
  });
  render(AutoExplain);
  expect(await screen.findByText(/GRANT VIEW SERVER STATE TO \[app\];/)).toBeTruthy();
});

test('shows why saving failed', async () => {
  mockIPC((cmd) => {
    if (cmd === 'listeners') return [listener];
    if (cmd === 'auto_explain')
      return { enabled: true, user: '', database: '', analyze: false, hasPassword: false };
    if (cmd === 'set_auto_explain') throw 'Enter the user and the database to log in with.';
  });
  render(AutoExplain);
  await fireEvent.click(await screen.findByRole('button', { name: 'Save' }));
  expect((await screen.findByRole('alert')).textContent).toContain('Enter the user');
});
