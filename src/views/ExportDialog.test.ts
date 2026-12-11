import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import ExportDialog from './ExportDialog.svelte';

function backend(fail = false) {
  const calls: Record<string, unknown>[] = [];
  mockIPC((cmd, args) => {
    if (cmd !== 'export_log') return;
    calls.push(args as Record<string, unknown>);
    if (fail) throw 'Enter a file name without folders.';
    return '/home/me/Downloads/' + (args as { fileName: string }).fileName;
  });
  return calls;
}

test('exports the current view in the chosen format', async () => {
  const calls = backend();
  render(ExportDialog, { filter: { status: 'error' }, onclose: () => {} });
  expect(screen.getByText(/stay masked/)).toBeTruthy();
  await fireEvent.change(screen.getByRole('combobox'), { target: { value: 'csv' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Export' }));
  await waitFor(() => expect(screen.getByRole('status').textContent).toContain('querytap-log.csv'));
  expect(calls).toEqual([
    { filter: { status: 'error' }, ids: [], format: 'csv', fileName: 'querytap-log.csv' },
  ]);
});

test('exports only the selected query when asked', async () => {
  const calls = backend();
  render(ExportDialog, { filter: {}, selectedId: 7, onclose: () => {} });
  expect((screen.getByLabelText(/selected query/) as HTMLInputElement).checked).toBe(true);
  await fireEvent.click(screen.getByRole('button', { name: 'Export' }));
  await waitFor(() => expect(calls[0].ids).toEqual([7]));
});

test('shows an error from the backend', async () => {
  backend(true);
  const onclose = vi.fn();
  render(ExportDialog, { filter: {}, onclose });
  await fireEvent.click(screen.getByRole('button', { name: 'Export' }));
  expect((await screen.findByRole('alert')).textContent).toContain('without folders');
  await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(onclose).toHaveBeenCalled();
});
