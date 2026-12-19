import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import DeleteCaptures from './DeleteCaptures.svelte';

function backend(count = 12) {
  const calls: { cmd: string; args: unknown }[] = [];
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    if (cmd === 'listeners') return [{ id: 3, name: 'orders db' }];
    if (cmd === 'count_deletable') return count;
    if (cmd === 'delete_captures') return { queries: count };
  });
  return calls;
}

test('counts a range for one listener, then deletes it', async () => {
  const calls = backend();
  const ondeleted = vi.fn();
  render(DeleteCaptures, { ondeleted });
  expect((screen.getByText('Delete…') as HTMLButtonElement).disabled).toBe(true);
  await fireEvent.input(screen.getByLabelText('From'), { target: { value: '2026-12-01T00:00' } });
  await fireEvent.change(await screen.findByLabelText('Listener'), { target: { value: '3' } });
  await screen.findByText('orders db');
  await fireEvent.change(screen.getByLabelText('Listener'), { target: { value: '3' } });
  await fireEvent.click(screen.getByText('Delete…'));
  await fireEvent.click(await screen.findByText('Delete 12 queries'));
  expect(await screen.findByText('Deleted 12 queries and their stats.')).toBeTruthy();
  const scope = {
    kind: 'filter',
    filter: { sinceMs: new Date('2026-12-01T00:00').getTime(), untilMs: undefined, listener: 3 },
  };
  expect(calls).toContainEqual({ cmd: 'count_deletable', args: { scope } });
  expect(calls).toContainEqual({ cmd: 'delete_captures', args: { scope } });
  expect(ondeleted).toHaveBeenCalled();
});

test('says when nothing matches', async () => {
  const calls = backend(0);
  render(DeleteCaptures, { ondeleted: () => {} });
  await fireEvent.input(screen.getByLabelText('To'), { target: { value: '2020-01-01T00:00' } });
  await fireEvent.click(screen.getByText('Delete…'));
  expect(await screen.findByText('No queries match.')).toBeTruthy();
  expect(calls.some((c) => c.cmd === 'delete_captures')).toBe(false);
});
