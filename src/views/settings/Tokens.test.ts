import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { beforeEach, expect, test } from 'vitest';
import { session, type ApiToken } from '../../lib/api';
import { remote } from '../../lib/server.svelte';
import Tokens from './Tokens.svelte';

const DAY = 24 * 60 * 60 * 1000;

function token(id: number, name: string, fields: Partial<ApiToken> = {}): ApiToken {
  return {
    id,
    name,
    role: 'viewer',
    createdAtMs: Date.now() - 10 * DAY,
    lastUsedAtMs: null,
    lastUsedFrom: null,
    expiresAtMs: Date.now() + 60 * DAY,
    oldSecretUntilMs: null,
    ...fields,
  };
}

function backend() {
  const calls: { cmd: string; args: unknown }[] = [];
  let tokens = [
    token(1, 'initial admin', { role: 'admin', expiresAtMs: null }),
    token(2, 'grafana', {
      expiresAtMs: Date.now() + 3 * DAY,
      lastUsedAtMs: Date.now() - 2 * 60 * 60 * 1000,
      lastUsedFrom: '10.0.0.5',
    }),
  ];
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    if (cmd === 'tokens') return tokens;
    if (cmd === 'create_token') {
      const { name, role } = args as { name: string; role: ApiToken['role'] };
      const record = token(3, name, { role });
      tokens = [...tokens, record];
      return { token: 'qtp_new_secret', record };
    }
    if (cmd === 'rotate_token') {
      const { id } = args as { id: number };
      const record = { ...tokens.find((t) => t.id === id)!, oldSecretUntilMs: Date.now() + DAY };
      tokens = tokens.map((t) => (t.id === id ? record : t));
      return { token: 'qtp_rotated_secret', record };
    }
    if (cmd === 'revoke_token') {
      const { id } = args as { id: number };
      tokens = tokens.filter((t) => t.id !== id);
      return null;
    }
  });
  return calls;
}

beforeEach(() => {
  // Tokens live on a server, so the screen only shows there.
  session.remote = true;
  session.role = 'admin';
  remote.expiringTokens = [];
});

test('lists tokens with warnings, last use and address', async () => {
  backend();
  render(Tokens);
  expect(await screen.findByText('Never. Set an expiry.')).toBeTruthy();
  expect(screen.getByText('In 3 days').classList.contains('warn')).toBe(true);
  expect(screen.getByText('from 10.0.0.5')).toBeTruthy();
  expect(screen.getByText(/2 hours ago/)).toBeTruthy();
  expect(remote.expiringTokens.map((t) => t.name)).toEqual(['grafana']);
});

test('creates a token and shows the secret once', async () => {
  const calls = backend();
  render(Tokens);
  await screen.findByText('grafana');
  await fireEvent.input(screen.getByLabelText('Name'), { target: { value: 'ci' } });
  await fireEvent.change(screen.getByLabelText('Role'), { target: { value: 'operator' } });
  await fireEvent.change(screen.getByLabelText('Expires'), { target: { value: '30' } });
  await fireEvent.click(screen.getByText('Create token'));
  expect(await screen.findByText('qtp_new_secret')).toBeTruthy();
  expect(calls).toContainEqual({
    cmd: 'create_token',
    args: { name: 'ci', role: 'operator', expiresDays: 30 },
  });
  expect(await screen.findByText('ci')).toBeTruthy();
});

test('rotates after a confirm and says how long the old secret works', async () => {
  const calls = backend();
  render(Tokens);
  await screen.findByText('grafana');
  await fireEvent.click(screen.getAllByText('Rotate')[1]);
  expect(calls.some((c) => c.cmd === 'rotate_token')).toBe(false);
  await fireEvent.click(screen.getByText('Confirm rotate'));
  expect(await screen.findByText('qtp_rotated_secret')).toBeTruthy();
  expect(screen.getByText(/Token grafana has a new secret\. The old one works until/)).toBeTruthy();
  expect(calls).toContainEqual({ cmd: 'rotate_token', args: { id: 2 } });
  expect(await screen.findByText(/Old secret works until/)).toBeTruthy();
});

test('revokes after a confirm', async () => {
  const calls = backend();
  render(Tokens);
  await screen.findByText('grafana');
  await fireEvent.click(screen.getAllByText('Revoke')[1]);
  await fireEvent.click(screen.getByText('Confirm revoke'));
  expect(calls).toContainEqual({ cmd: 'revoke_token', args: { id: 2 } });
  await expect.poll(() => screen.queryByText('grafana')).toBeNull();
});

test('shows server errors', async () => {
  mockIPC((cmd) => {
    if (cmd === 'tokens') return [];
    if (cmd === 'create_token') throw 'Tokens must expire within 30 days on this server.';
  });
  render(Tokens);
  expect(await screen.findByText('No tokens yet.')).toBeTruthy();
  await fireEvent.input(screen.getByLabelText('Name'), { target: { value: 'ci' } });
  await fireEvent.click(screen.getByText('Create token'));
  expect(await screen.findByRole('alert')).toHaveProperty(
    'textContent',
    'Tokens must expire within 30 days on this server.',
  );
});
