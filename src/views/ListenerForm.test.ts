import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import type { ListenerDef } from '../lib/api';
import ListenerForm from './ListenerForm.svelte';

const def: ListenerDef = {
  id: 4,
  name: 'orders-db',
  engine: 'postgres',
  bindHost: '127.0.0.1',
  bindPort: 6543,
  upstreamHost: 'localhost',
  upstreamPort: 5432,
  autoStart: false,
  capture: 'parameters',
  tlsMode: 'off',
  tlsCaFile: '',
  tlsClientCert: '',
  tlsClientKey: '',
  clientTls: 'off',
  clientTlsSource: 'local',
  clientTlsCert: '',
  clientTlsKey: '',
};

test('keeps the form open and shows a start error', async () => {
  mockIPC((cmd, args) => {
    if (cmd === 'save_listener') {
      const saved = (args as { def: ListenerDef }).def;
      return { ...saved, state: 'error', error: 'Port 6543 is already in use.', connections: 0 };
    }
  });
  const onclose = vi.fn();
  render(ListenerForm, { def, running: true, onclose });
  await fireEvent.click(screen.getByRole('button', { name: 'Save and restart' }));
  expect(await screen.findByRole('alert')).toHaveProperty(
    'textContent',
    'Port 6543 is already in use.',
  );
  expect(onclose).not.toHaveBeenCalled();
});

test('warns when binding to all interfaces', async () => {
  render(ListenerForm, { def, running: false, onclose: () => {} });
  await fireEvent.change(screen.getByLabelText('Bind address'), { target: { value: '0.0.0.0' } });
  expect(screen.getByText('Other computers on your network can reach this listener.')).toBeTruthy();
});

test('confirms before deleting', async () => {
  const deleted: unknown[] = [];
  mockIPC((cmd, args) => {
    if (cmd === 'delete_listener') deleted.push(args);
  });
  const onclose = vi.fn();
  render(ListenerForm, { def, running: false, onclose });
  await fireEvent.click(screen.getByRole('button', { name: 'Delete listener…' }));
  expect(deleted).toEqual([]);
  await fireEvent.click(screen.getByRole('button', { name: 'Delete orders-db' }));
  await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
  expect(deleted).toEqual([{ id: 4 }]);
});

test('saves the capture level', async () => {
  const saved: ListenerDef[] = [];
  mockIPC((cmd, args) => {
    if (cmd === 'save_listener') {
      const listener = (args as { def: ListenerDef }).def;
      saved.push(listener);
      return { ...listener, state: 'running', error: null, connections: 0 };
    }
  });
  render(ListenerForm, { def, running: false, onclose: () => {} });
  await fireEvent.change(screen.getByLabelText('What to keep'), { target: { value: 'responses' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await vi.waitFor(() => expect(saved[0]?.capture).toBe('responses'));
});

test('shows the TLS fields for the selected mode', async () => {
  render(ListenerForm, { def, running: false, onclose: vi.fn() });
  expect(screen.queryByLabelText(/CA bundle/)).toBeNull();
  await fireEvent.change(screen.getByLabelText('TLS mode'), { target: { value: 'verify' } });
  expect(screen.getByLabelText(/CA bundle/)).toBeTruthy();
  expect(screen.getByLabelText(/Client certificate/)).toBeTruthy();
  await fireEvent.change(screen.getByLabelText('TLS mode'), { target: { value: 'no-verify' } });
  expect(screen.queryByLabelText(/CA bundle/)).toBeNull();
});

test('sends the paths of your own certificate files', async () => {
  const saved: ListenerDef[] = [];
  mockIPC((cmd, args) => {
    if (cmd === 'save_listener') {
      saved.push((args as { def: ListenerDef }).def);
      return { ...saved[0], state: 'running', error: null, connections: 0 };
    }
  });
  render(ListenerForm, { def, running: false, onclose: () => {} });
  expect(screen.queryByLabelText('Certificate file')).toBeNull();
  await fireEvent.change(screen.getByLabelText('Encrypt connections from your apps'), {
    target: { value: 'require' },
  });
  expect(screen.queryByLabelText('Certificate file')).toBeNull();
  await fireEvent.change(screen.getByLabelText('Certificate'), { target: { value: 'ca' } });
  await fireEvent.input(screen.getByLabelText('Certificate file'), {
    target: { value: '/certs/my-ca.pem' },
  });
  await fireEvent.input(screen.getByLabelText('Private key file'), {
    target: { value: '/certs/my-ca.key' },
  });
  await fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await vi.waitFor(() => expect(saved).toHaveLength(1));
  expect(saved[0]).toMatchObject({
    clientTls: 'require',
    clientTlsSource: 'ca',
    clientTlsCert: '/certs/my-ca.pem',
    clientTlsKey: '/certs/my-ca.key',
  });
});

test('switching to MySQL moves default ports and changes the connection string', async () => {
  let saved: ListenerDef | undefined;
  mockIPC((cmd, args) => {
    if (cmd === 'save_listener') {
      saved = (args as { def: ListenerDef }).def;
      return { ...saved, state: 'running', error: null, connections: 0 };
    }
  });
  render(ListenerForm, {
    def: { ...def, id: 0, tlsMode: 'verify' },
    running: false,
    onclose: vi.fn(),
  });
  await fireEvent.change(screen.getByLabelText('Database engine'), { target: { value: 'mysql' } });
  expect(screen.getByText('Upstream MySQL or MariaDB server')).toBeTruthy();
  expect(screen.getByText(/^mysql:\/\/USER:PASSWORD@127\.0\.0\.1:3307\/DATABASE$/)).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: 'Save and start' }));
  expect(saved).toMatchObject({
    engine: 'mysql',
    bindPort: 3307,
    upstreamPort: 3306,
  });
});
