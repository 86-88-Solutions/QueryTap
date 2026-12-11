import { mockIPC } from '@tauri-apps/api/mocks';
import { render, screen, waitFor } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import AskAiButton from './AskAiButton.svelte';

test('is disabled with a hint until a provider is saved', async () => {
  mockIPC((cmd) => {
    if (cmd === 'ask_ai_settings') return { configured: false };
  });
  render(AskAiButton, { request: { queryId: 1 } });
  expect(await screen.findByRole('button', { name: 'Set up Ask AI' })).toBeTruthy();
  expect((screen.getByRole('button', { name: 'Ask AI' }) as HTMLButtonElement).disabled).toBe(true);
});

test('is on once a provider is saved', async () => {
  mockIPC((cmd) => {
    if (cmd === 'ask_ai_settings') return { configured: true };
  });
  render(AskAiButton, { request: { queryId: 1 } });
  await waitFor(() =>
    expect((screen.getByRole('button', { name: 'Ask AI' }) as HTMLButtonElement).disabled).toBe(
      false,
    ),
  );
});
