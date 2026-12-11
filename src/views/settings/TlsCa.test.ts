import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import TlsCa from './TlsCa.svelte';

const ca = {
  name: 'QueryTap local CA',
  fingerprint: 'AB:CD',
  expires: 2_000_000_000,
  certPath: '/data/local-ca.pem',
  trusted: false,
};

function backend(initial: typeof ca | null, declined = true) {
  const calls: { cmd: string; args: unknown }[] = [];
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    if (cmd === 'ca_status') return initial;
    if (cmd === 'regenerate_ca') return ca;
    if (cmd === 'export_ca') {
      const jks = (args as { format: string }).format === 'jks';
      return {
        path: `/home/me/Downloads/querytap-local-ca.${jks ? 'jks' : 'pem'}`,
        password: jks ? 'abc123' : null,
      };
    }
    if (cmd === 'trust_ca' && declined) throw 'Administrator approval was declined.';
    if (cmd === 'trust_ca') initial = { ...ca, trusted: true };
    if (cmd === 'untrust_ca') initial = { ...ca, trusted: false };
  });
  return calls;
}

test('shows the CA fingerprint and exports it', async () => {
  const calls = backend(ca);
  render(TlsCa);
  expect(await screen.findByText('AB:CD')).toBeTruthy();
  await fireEvent.click(screen.getByText('Export PEM'));
  await screen.findByText('Saved /home/me/Downloads/querytap-local-ca.pem');
  expect(calls).toContainEqual({ cmd: 'export_ca', args: { format: 'pem' } });
});

test('shows the password of an exported Java truststore', async () => {
  backend(ca);
  render(TlsCa);
  await fireEvent.click(await screen.findByText('Export Java truststore'));
  await screen.findByText(
    'Saved /home/me/Downloads/querytap-local-ca.jks. Truststore password: abc123',
  );
});

test('trusts the CA and offers to remove it again', async () => {
  const calls = backend(ca, false);
  render(TlsCa);
  await fireEvent.click(await screen.findByText('Trust in system store'));
  await screen.findByText('Added the CA to the system trust store.');
  await fireEvent.click(await screen.findByText('Remove from system store'));
  await screen.findByText('Removed the CA from the system trust store.');
  expect(calls.map((c) => c.cmd)).toContain('untrust_ca');
  expect(await screen.findByText('Not trusted')).toBeTruthy();
});

test('offers to create a missing CA', async () => {
  const calls = backend(null);
  render(TlsCa);
  await fireEvent.click(await screen.findByText('Create CA'));
  await screen.findByText('AB:CD');
  expect(calls.some((c) => c.cmd === 'regenerate_ca')).toBe(true);
});

test('asks before replacing the CA and reports a declined trust', async () => {
  const calls = backend(ca);
  render(TlsCa);
  await fireEvent.click(await screen.findByText('Regenerate CA…'));
  expect(calls.some((c) => c.cmd === 'regenerate_ca')).toBe(false);
  await fireEvent.click(screen.getByText('Cancel'));
  await fireEvent.click(screen.getByText('Trust in system store'));
  expect((await screen.findByRole('alert')).textContent).toContain('declined');
});
