import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import Server from './Server.svelte';

function backend() {
  const calls: { cmd: string; args: unknown }[] = [];
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    if (cmd === 'servers') return { profiles: [], active: null, connected: null };
    if (cmd === 'probe_server') {
      return {
        url: 'https://qt.example.com:7420',
        version: '0.7.0',
        apiVersion: 1,
        sso: null,
        ca: null,
      };
    }
    if (cmd === 'save_server') {
      const { profile } = args as { profile: Record<string, unknown> };
      return { ...profile, id: 1 };
    }
    if (cmd === 'connect_server') {
      return {
        id: 1,
        name: 'qt.example.com',
        url: 'https://qt.example.com:7420',
        version: '0.7.0',
        caller: { name: 'ci', role: 'admin' },
      };
    }
  });
  return calls;
}

test('adds a server with a client certificate', async () => {
  const calls = backend();
  render(Server);
  await fireEvent.input(screen.getByPlaceholderText('https://querytap.example.com:7420'), {
    target: { value: 'https://qt.example.com:7420' },
  });
  await fireEvent.input(screen.getByLabelText('Certificate file (.p12)'), {
    target: { value: ' /home/me/laptop.p12 ' },
  });
  await fireEvent.input(screen.getByLabelText('File password'), {
    target: { value: 'twelve chars or more' },
  });
  await fireEvent.click(screen.getByText('Check'));
  const certificate = { path: '/home/me/laptop.p12', password: 'twelve chars or more' };
  expect(calls).toContainEqual({
    cmd: 'probe_server',
    args: { url: 'https://qt.example.com:7420', certificate },
  });
  await fireEvent.input(await screen.findByLabelText('API token'), {
    target: { value: 'qtp_abc' },
  });
  await fireEvent.click(screen.getByText('Save and connect'));
  await screen.findByText('Connected.');
  const save = calls.find((c) => c.cmd === 'save_server')!.args as {
    token: string;
    certificate: unknown;
  };
  expect(save.token).toBe('qtp_abc');
  expect(save.certificate).toEqual(certificate);
});

test('sends no certificate when none is given', async () => {
  const calls = backend();
  render(Server);
  await fireEvent.input(screen.getByPlaceholderText('https://querytap.example.com:7420'), {
    target: { value: 'https://qt.example.com:7420' },
  });
  await fireEvent.click(screen.getByText('Check'));
  await screen.findByLabelText('API token');
  expect(calls).toContainEqual({
    cmd: 'probe_server',
    args: { url: 'https://qt.example.com:7420', certificate: null },
  });
});
