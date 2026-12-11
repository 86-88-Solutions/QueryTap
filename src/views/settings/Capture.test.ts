import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import type { MaskConfig } from '../../lib/api';
import Capture from './Capture.svelte';

test('saves masking rules', async () => {
  const saved: MaskConfig[] = [];
  mockIPC((cmd, args) => {
    if (cmd === 'masking') return { mode: 'rules', columns: ['password'], patterns: [] };
    if (cmd === 'set_masking') saved.push((args as { masking: MaskConfig }).masking);
  });
  render(Capture);
  const columns = await screen.findByLabelText('Column names');
  await fireEvent.input(columns, { target: { value: 'password\n pin \n\n' } });
  await fireEvent.change(columns);
  await waitFor(() =>
    expect(saved.at(-1)).toEqual({ mode: 'rules', columns: ['password', 'pin'], patterns: [] }),
  );

  await fireEvent.click(screen.getByRole('radio', { name: /Mask everything/ }));
  await waitFor(() => expect(saved.at(-1)?.mode).toBe('all'));
  expect((columns as HTMLTextAreaElement).disabled).toBe(true);
});

test('shows an invalid pattern error', async () => {
  mockIPC((cmd) => {
    if (cmd === 'masking') return { mode: 'rules', columns: [], patterns: [] };
    if (cmd === 'set_masking') throw 'The pattern ( is not valid';
  });
  render(Capture);
  const patterns = await screen.findByLabelText('Patterns');
  await fireEvent.input(patterns, { target: { value: '(' } });
  await fireEvent.change(patterns);
  expect((await screen.findByRole('alert')).textContent).toContain('not valid');
});
