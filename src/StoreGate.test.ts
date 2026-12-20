import { emit } from '@tauri-apps/api/event';
import { mockIPC } from '@tauri-apps/api/mocks';
import { createRawSnippet } from 'svelte';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import StoreGate from './StoreGate.svelte';
import type { StoreStatus } from './lib/store-api';

const children = createRawSnippet(() => ({ render: () => '<p>the app</p>' }));

function backend(status: StoreStatus) {
  const calls: string[] = [];
  mockIPC(
    (cmd) => {
      calls.push(cmd);
      if (cmd === 'store_status') return status;
      if (cmd === 'start_fresh') return '/data/captures-unreadable-1.db';
    },
    { shouldMockEvents: true },
  );
  return calls;
}

test('shows the app once the store is open', async () => {
  backend({ state: 'ready' });
  render(StoreGate, { children });
  expect(await screen.findByText('the app')).toBeTruthy();
});

test('shows encryption progress, then the app', async () => {
  backend({ state: 'encrypting', percent: 40 });
  render(StoreGate, { children });
  const bar = await screen.findByRole('progressbar');
  expect(bar.getAttribute('aria-valuenow')).toBe('40');
  await emit('store-status', { state: 'encrypting', percent: 75 });
  expect((await screen.findByText('75%')).textContent).toBe('75%');
  await emit('store-status', { state: 'ready' });
  expect(await screen.findByText('the app')).toBeTruthy();
});

test('offers to start fresh when the key is lost', async () => {
  const calls = backend({ state: 'failed', message: 'The key is gone.', canStartFresh: true });
  render(StoreGate, { children });
  expect(await screen.findByText('The key is gone.')).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: 'Start fresh…' }));
  await fireEvent.click(screen.getByRole('button', { name: 'Start with an empty store' }));
  expect(calls).toContain('start_fresh');
  expect(screen.queryByText('the app')).toBeNull();
});

test('has no start fresh for other failures', async () => {
  backend({ state: 'failed', message: 'Disk full.', canStartFresh: false });
  render(StoreGate, { children });
  expect(await screen.findByText('Disk full.')).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Start fresh…' })).toBeNull();
});
