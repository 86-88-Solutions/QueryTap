import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import Mcp from './Mcp.svelte';

function backend() {
  const calls: { cmd: string; args: unknown }[] = [];
  let status = {
    enabled: false,
    port: 7421,
    hasToken: false,
    running: false,
    url: 'http://127.0.0.1:7421/mcp',
    error: null,
  };
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    if (cmd === 'mcp_settings') return status;
    if (cmd === 'set_mcp_settings') {
      const { enabled, port } = args as { enabled: boolean; port: number };
      status = { ...status, enabled, port, running: enabled && status.hasToken };
      return status;
    }
    if (cmd === 'new_mcp_token') {
      status = { ...status, hasToken: true, running: status.enabled };
      return 'qtm_shown_once';
    }
  });
  return calls;
}

test('turns on, then starts once a token exists', async () => {
  const calls = backend();
  render(Mcp);
  await fireEvent.click(await screen.findByLabelText('Serve MCP on this computer'));
  expect(calls).toContainEqual({ cmd: 'set_mcp_settings', args: { enabled: true, port: 7421 } });
  expect(await screen.findByText('Create a token to start the server.')).toBeTruthy();

  await fireEvent.click(screen.getByText('Create token'));
  expect(await screen.findByText('qtm_shown_once')).toBeTruthy();
  expect(await screen.findByText('Serving MCP at http://127.0.0.1:7421/mcp')).toBeTruthy();
});

test('local only: MCP calls never go to a server', async () => {
  const calls = backend();
  render(Mcp);
  await screen.findByText('Create token');
  expect(calls.map((c) => c.cmd)).toEqual(['mcp_settings']);
});
