import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import type { ListenerStatus } from '../lib/api';
import Listeners from './Listeners.svelte';

const orders: ListenerStatus = {
  id: 1,
  name: 'orders-db',
  engine: 'postgres',
  bindHost: '127.0.0.1',
  bindPort: 6543,
  upstreamHost: 'localhost',
  upstreamPort: 5432,
  autoStart: true,
  capture: 'parameters',
  tlsMode: 'off',
  tlsCaFile: '',
  tlsClientCert: '',
  tlsClientKey: '',
  clientTls: 'off',
  clientTlsSource: 'local',
  clientTlsCert: '',
  clientTlsKey: '',
  state: 'running',
  error: null,
  connections: 3,
};

function backend(listeners: ListenerStatus[]) {
  const calls: { cmd: string; args: unknown }[] = [];
  mockIPC(
    (cmd, args) => {
      calls.push({ cmd, args });
      if (cmd === 'listeners') return listeners;
      if (cmd === 'save_listener') {
        const def = (args as { def: ListenerStatus }).def;
        return { ...def, id: 2, state: 'running', error: null, connections: 0 };
      }
    },
    { shouldMockEvents: true },
  );
  return calls;
}

test('lists listeners with status and connections', async () => {
  backend([
    orders,
    {
      ...orders,
      id: 2,
      name: 'billing',
      engine: 'postgres',
      bindPort: 6544,
      state: 'error',
      error: 'Port 6544 is already in use.',
    },
  ]);
  render(Listeners);
  expect(await screen.findByText('orders-db')).toBeTruthy();
  expect(screen.getByText('Port 6544 is already in use.')).toBeTruthy();
  expect(screen.getByText('postgres://USER:PASSWORD@127.0.0.1:6543/DATABASE')).toBeTruthy();
  expect(screen.getByText('of 2').parentElement?.textContent).toBe('1 of 2');
});

test('stops a running listener', async () => {
  const calls = backend([orders]);
  render(Listeners);
  await fireEvent.click(await screen.findByRole('button', { name: 'Stop' }));
  expect(calls).toContainEqual({ cmd: 'stop_listener', args: { id: 1 } });
});

test('adds a listener on the next free port', async () => {
  const calls = backend([orders]);
  render(Listeners);
  await fireEvent.click(await screen.findByRole('button', { name: '+ Add listener' }));
  await fireEvent.input(screen.getByLabelText('Name'), { target: { value: 'reports' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save and start' }));
  await screen.findByText('orders-db');
  expect(calls).toContainEqual({
    cmd: 'save_listener',
    args: {
      def: {
        id: 0,
        name: 'reports',
        engine: 'postgres',
        bindHost: '127.0.0.1',
        bindPort: 6544,
        upstreamHost: 'localhost',
        upstreamPort: 5432,
        autoStart: true,
        capture: 'parameters',
        tlsMode: 'verify',
        tlsCaFile: '',
        tlsClientCert: '',
        tlsClientKey: '',
        clientTls: 'off',
        clientTlsSource: 'local',
        clientTlsCert: '',
        clientTlsKey: '',
      },
    },
  });
});

test('shows the empty state', async () => {
  backend([]);
  render(Listeners);
  expect(await screen.findByText('No listeners yet')).toBeTruthy();
});

test('a server viewer sees listeners without the controls to change them', async () => {
  const { session } = await import('../lib/api');
  session.remote = true;
  session.role = 'viewer';
  backend([orders]);
  render(Listeners);
  expect(await screen.findByText('orders-db')).toBeTruthy();
  expect(screen.queryByRole('button', { name: '+ Add listener' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Stop' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Edit' })).toBeNull();
});

test('shows SQL Server listeners and engines this app does not know', async () => {
  const other = 'future' as ListenerStatus['engine'];
  backend([
    { ...orders, engine: 'sqlserver', bindPort: 14330 },
    { ...orders, id: 2, name: 'next', engine: other },
  ]);
  render(Listeners);
  expect(await screen.findByText('SQL Server')).toBeTruthy();
  expect(screen.getByText(/^Server=127\.0\.0\.1,14330;/)).toBeTruthy();
  expect(screen.getByText('future')).toBeTruthy();
  expect(screen.getByText('Update the app to edit')).toBeTruthy();
  expect(screen.getAllByRole('button', { name: 'Edit' })).toHaveLength(1);
});
