import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import { confirmation } from '../lib/askai.svelte';
import { parseMarkdown } from '../lib/markdown';
import AskAiPanel from './AskAiPanel.svelte';

const answer = '## What it does\n\nReads **one** order by `id`.\n\n```sql\nselect 1;\n```\n';

function backend() {
  const calls: string[] = [];
  mockIPC((cmd) => {
    calls.push(cmd);
    if (cmd === 'ask_ai_preview') return { system: 'Be brief.', user: 'Query: select 1' };
    if (cmd === 'ask_ai') return answer;
  });
  return calls;
}

test('shows what will be sent and sends only after confirming', async () => {
  confirmation.done = false;
  const calls = backend();
  render(AskAiPanel, { request: { queryId: 1 }, onclose: () => {} });
  expect(await screen.findByText('Query: select 1')).toBeTruthy();
  expect(calls).not.toContain('ask_ai');
  await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
  expect(await screen.findByText('What it does')).toBeTruthy();
  expect(calls).toContain('ask_ai');
  expect(confirmation.done).toBe(true);
});

test('skips the confirmation after the first send and copies SQL', async () => {
  confirmation.done = true;
  const calls = backend();
  const writeText = vi.fn();
  Object.assign(navigator, { clipboard: { writeText } });
  render(AskAiPanel, { request: { queryId: 1 }, onclose: () => {} });
  await fireEvent.click(await screen.findByRole('button', { name: /Copy/ }));
  expect(writeText).toHaveBeenCalledWith('select 1;');
  expect(calls).not.toContain('ask_ai_preview');
  expect(screen.getByText('one').tagName).toBe('STRONG');
});

test('shows a failure with a link to the settings', async () => {
  confirmation.done = true;
  mockIPC((cmd) => {
    if (cmd === 'ask_ai') throw 'The provider rejected the API key.';
  });
  render(AskAiPanel, { request: { queryId: 1 }, onclose: () => {} });
  expect(await screen.findByText(/rejected the API key/)).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Open Ask AI settings' })).toBeTruthy();
});

test('reads markdown into blocks', () => {
  const blocks = parseMarkdown('# T\n\n- a\n- b\n\ntext `x`\n\n```\ncode\n```');
  expect(blocks.map((b) => b.type)).toEqual(['heading', 'list', 'paragraph', 'code']);
});
