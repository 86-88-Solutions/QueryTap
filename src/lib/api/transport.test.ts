import { expect, test, vi } from 'vitest';
import { call, can, runsOnServer, session } from './transport.svelte';

test('remote mode sends server commands through the app, and keeps the rest local', async () => {
  // The real mocks, without the test setup's unwrapping, to see what the app sends.
  const { mockIPC } =
    await vi.importActual<typeof import('@tauri-apps/api/mocks')>('@tauri-apps/api/mocks');
  const seen: string[] = [];
  mockIPC((cmd, args) => {
    const inner = (args as { command?: string }).command;
    seen.push(inner ? `${cmd}:${inner}` : cmd);
    return null;
  });
  session.remote = true;
  await call('queries', { filter: {} });
  await call('ask_ai_settings');
  session.remote = false;
  await call('queries', { filter: {} });
  expect(seen).toEqual(['remote:queries', 'ask_ai_settings', 'queries']);
  expect(runsOnServer('save_listener')).toBe(true);
  expect(runsOnServer('trust_ca')).toBe(false);
});

test('roles gate actions in remote mode only', () => {
  session.remote = true;
  session.role = 'operator';
  expect([can('viewer'), can('operator'), can('admin')]).toEqual([true, true, false]);
  session.remote = false;
  expect(can('admin')).toBe(true);
});
