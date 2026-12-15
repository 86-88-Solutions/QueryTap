import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import AskAi from './AskAi.svelte';

const empty = {
  kind: null,
  preset: '',
  baseUrl: '',
  model: '',
  hasKey: false,
  keychainError: null,
  configured: false,
};

test('saves an Anthropic key and the default model', async () => {
  const saved: Record<string, unknown>[] = [];
  mockIPC((cmd, args) => {
    if (cmd === 'ask_ai_settings') return empty;
    if (cmd === 'set_ask_ai_settings') {
      saved.push(args as Record<string, unknown>);
      return { ...empty, kind: 'anthropic', hasKey: true, configured: true };
    }
  });
  render(AskAi);
  const model = (await screen.findByLabelText('Model')) as HTMLInputElement;
  expect(model.value).toBe('claude-sonnet-5-5');
  await fireEvent.input(screen.getByLabelText('API key'), { target: { value: 'sk-test' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(saved).toHaveLength(1));
  expect(saved[0]).toEqual({
    settings: { kind: 'anthropic', preset: '', baseUrl: '', model: 'claude-sonnet-5-5' },
    apiKey: 'sk-test',
  });
  expect(await screen.findByText('Saved.')).toBeTruthy();
});

test('a preset fills the base URL and a local runner needs no key', async () => {
  mockIPC((cmd) => {
    if (cmd === 'ask_ai_settings') return empty;
  });
  render(AskAi);
  const provider = await screen.findByLabelText('Provider');
  await fireEvent.change(provider, { target: { value: 'openai' } });
  await fireEvent.change(screen.getByLabelText('Host'), { target: { value: 'groq' } });
  expect((screen.getByLabelText('Base URL') as HTMLInputElement).value).toBe(
    'https://api.groq.com/openai/v1',
  );
  await fireEvent.change(provider, { target: { value: 'local' } });
  expect((screen.getByLabelText('Base URL') as HTMLInputElement).value).toBe(
    'http://localhost:11434/v1',
  );
  expect(screen.queryByLabelText('API key')).toBeNull();
});

test('lists models from a local runner', async () => {
  mockIPC((cmd) => {
    if (cmd === 'ask_ai_settings') return { ...empty, kind: 'local', baseUrl: 'http://x/v1' };
    if (cmd === 'ask_ai_models') return ['llama3', 'qwen'];
  });
  render(AskAi);
  await fireEvent.click(await screen.findByRole('button', { name: 'List models' }));
  expect(await screen.findByText(/2 found/)).toBeTruthy();
});

test('asks for a keychain when none is available and shows save errors', async () => {
  mockIPC((cmd) => {
    if (cmd === 'ask_ai_settings')
      return { ...empty, keychainError: 'Install GNOME Keyring or KWallet.' };
    if (cmd === 'set_ask_ai_settings') throw 'The OS keychain is not available';
  });
  render(AskAi);
  expect(await screen.findByText(/Install GNOME Keyring/)).toBeTruthy();
  expect((screen.getByLabelText('API key') as HTMLInputElement).disabled).toBe(true);
  await fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  expect(await screen.findAllByRole('alert')).toHaveLength(2);
});

test('test connection reports the result', async () => {
  mockIPC((cmd) => {
    if (cmd === 'ask_ai_settings') return { ...empty, kind: 'local', baseUrl: 'http://x/v1' };
    if (cmd === 'test_ask_ai') return null;
  });
  render(AskAi);
  await fireEvent.click(await screen.findByRole('button', { name: 'Test connection' }));
  expect(await screen.findByText(/connection works/)).toBeTruthy();
});

test('shows the connected server’s team key and how much of it is left', async () => {
  mockIPC((cmd) => {
    if (cmd === 'ask_ai_settings')
      return {
        ...empty,
        configured: true,
        server: { model: 'claude-sonnet-5-5', dailyLimit: 50, usedToday: 3 },
      };
  });
  render(AskAi);
  expect(await screen.findByText('Team key')).toBeTruthy();
  expect(screen.getByText(/3 of 50\s+questions used today/)).toBeTruthy();
});
