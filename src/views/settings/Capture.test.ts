import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import type { MaskConfig } from '../../lib/api';
import Capture from './Capture.svelte';

function backend(initial: MaskConfig, fail = '') {
  const calls: { cmd: string; args: Record<string, unknown> }[] = [];
  mockIPC((cmd, payload) => {
    const args = (payload ?? {}) as Record<string, unknown>;
    if (cmd === 'remote') {
      cmd = args.command as string;
      Object.assign(args, args.args);
    }
    calls.push({ cmd, args });
    if (cmd === 'masking') return initial;
    if (cmd === 'listeners') return [{ id: 1, name: 'orders' }];
    if (cmd === 'set_masking' && fail) throw fail;
    if (cmd === 'test_masking') {
      return {
        sql: "select 1 where email = '***'",
        params: [],
        dropped: false,
        fired: ['Column contains email'],
      };
    }
    if (cmd === 'apply_masking') return { checked: 10, changed: 3, dropped: 1 };
  });
  return calls;
}

const rule = (value: string) => ({
  name: '',
  enabled: true,
  match: { kind: 'column_contains' as const, value },
  action: 'mask' as const,
  listeners: [],
});

test('adds a preset rule and saves the rules', async () => {
  const calls = backend({ mode: 'rules', rules: [rule('password')] });
  render(Capture);
  const add = await screen.findByLabelText('Add a preset');
  await fireEvent.change(add, { target: { value: 'card' } });
  const actions = screen.getAllByLabelText('Action');
  await fireEvent.change(actions[1], { target: { value: 'keep_last4' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save rules' }));
  await waitFor(() => expect(calls.some((c) => c.cmd === 'set_masking')).toBe(true));
  const saved = calls.find((c) => c.cmd === 'set_masking')!.args.masking as MaskConfig;
  expect(saved.rules[1]).toEqual({
    name: '',
    enabled: true,
    match: { kind: 'preset', value: 'card' },
    action: 'keep_last4',
    listeners: [],
  });
});

test('switching mode saves at once and disables the rules', async () => {
  const calls = backend({ mode: 'rules', rules: [rule('password')] });
  render(Capture);
  await fireEvent.click(await screen.findByRole('radio', { name: /Mask everything/ }));
  await waitFor(() =>
    expect((calls.at(-1)?.args.masking as MaskConfig | undefined)?.mode).toBe('all'),
  );
  expect(screen.getByLabelText('Text').matches(':disabled')).toBe(true);
});

test('shows an invalid rule error', async () => {
  backend({ mode: 'rules', rules: [] }, 'The pattern ( is not valid');
  render(Capture);
  await fireEvent.click(await screen.findByRole('button', { name: 'Add rule' }));
  await fireEvent.click(screen.getByRole('button', { name: 'Save rules' }));
  expect((await screen.findByRole('alert')).textContent).toContain('not valid');
});

test('the test box shows the stored result and the rules that fired', async () => {
  const calls = backend({ mode: 'rules', rules: [rule('email')] });
  render(Capture);
  const sql = await screen.findByLabelText('SQL');
  await fireEvent.input(sql, { target: { value: "select 1 where email = 'a@b.c'" } });
  await fireEvent.click(screen.getByRole('button', { name: 'Test' }));
  expect(await screen.findByText("select 1 where email = '***'")).toBeTruthy();
  expect(screen.getByText('Rules that fired: Column contains email')).toBeTruthy();
  expect(calls.find((c) => c.cmd === 'test_masking')?.args).toMatchObject({
    sql: "select 1 where email = 'a@b.c'",
    params: [],
  });
});

test('applies the rules to stored captures after a confirm', async () => {
  const calls = backend({ mode: 'rules', rules: [rule('email')] });
  render(Capture);
  await fireEvent.click(await screen.findByRole('button', { name: 'Apply to stored captures…' }));
  expect(calls.some((c) => c.cmd === 'apply_masking')).toBe(false);
  await fireEvent.click(screen.getByRole('button', { name: 'Rewrite stored captures' }));
  expect(
    (await screen.findByText(/Checked 10 queries/)).textContent?.replace(/\s+/g, ' '),
  ).toContain('3 masked again, 1 deleted');
});
