import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import AuditLog from './AuditLog.svelte';
import type { AuditEntry } from '../../lib/api';

const entry = (id: number, action: string, detail = ''): AuditEntry => ({
  id,
  atMs: 1_766_000_000_000 + id,
  actor: 'app',
  action,
  detail,
  address: null,
});

function backend(brokenAt: number | null = null) {
  const calls: { cmd: string; args: Record<string, unknown> }[] = [];
  mockIPC((cmd, payload) => {
    const args = (payload ?? {}) as Record<string, unknown>;
    // In Remote mode the app sends server commands through `remote`.
    if (cmd === 'remote') {
      cmd = args.command as string;
      Object.assign(args, args.args);
    }
    calls.push({ cmd, args });
    if (cmd === 'audit_log') {
      const all = [
        entry(3, 'listener.delete', 'orders'),
        entry(2, 'export'),
        entry(1, 'listener.add', 'orders'),
      ];
      return args.action ? all.filter((e) => e.action.startsWith(`${args.action}.`)) : all;
    }
    if (cmd === 'audit_actions') return ['export', 'listener.add', 'listener.delete'];
    if (cmd === 'verify_audit') return { checked: 3, brokenAt, unhashed: 0 };
    if (cmd === 'export_audit') return '/home/me/Downloads/querytap-audit.csv';
  });
  return calls;
}

test('lists entries newest first and filters by action family', async () => {
  const calls = backend();
  render(AuditLog);
  expect(await screen.findByText('listener.delete')).toBeTruthy();
  const select = screen.getByLabelText('Action');
  await screen.findByRole('option', { name: 'listener' });
  await fireEvent.change(select, { target: { value: 'listener' } });
  await screen.findByText('listener.add');
  expect(screen.queryByText('export', { selector: 'code' })).toBeNull();
  expect(calls.at(-1)).toMatchObject({ cmd: 'audit_log', args: { action: 'listener' } });
});

test('verify reports an intact chain', async () => {
  backend();
  render(AuditLog);
  await fireEvent.click(await screen.findByRole('button', { name: 'Verify' }));
  expect((await screen.findByRole('status')).textContent).toContain('Chain intact: 3 entries');
});

test('verify names the first broken entry', async () => {
  backend(2);
  render(AuditLog);
  await fireEvent.click(await screen.findByRole('button', { name: 'Verify' }));
  expect((await screen.findByRole('alert')).textContent).toContain('breaks at entry 2');
});

test('exports the log', async () => {
  const calls = backend();
  render(AuditLog);
  await fireEvent.click(await screen.findByRole('button', { name: 'Export' }));
  await screen.findByText('Saved to /home/me/Downloads/querytap-audit.csv');
  expect(calls.find((c) => c.cmd === 'export_audit')?.args).toMatchObject({ format: 'csv' });
});
