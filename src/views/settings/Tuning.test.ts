import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import type { Rules, Tuning as TuningSettings } from '../../lib/api';
import Tuning from './Tuning.svelte';

const rules = { slowQueryMs: 200, nPlusOneCount: 10 } as Rules;

test('saves a listener override and a table exclusion', async () => {
  const saved: TuningSettings[] = [];
  mockIPC((cmd, args) => {
    if (cmd === 'tuning') return { listeners: {}, muted: [], exclusions: [] };
    if (cmd === 'listeners') return [{ id: 3, name: 'Staging' }];
    if (cmd === 'set_tuning') saved.push((args as { tuning: TuningSettings }).tuning);
  });
  render(Tuning, { rules });

  await screen.findByRole('option', { name: 'Staging' });
  await fireEvent.change(screen.getByLabelText('Listener'), { target: { value: '3' } });
  const slow = await screen.findByLabelText('Override: Slower than (ms)');
  expect(slow.getAttribute('placeholder')).toBe('200');
  await fireEvent.input(slow, { target: { value: '800' } });
  await fireEvent.change(slow);
  await fireEvent.change(screen.getByLabelText('Override: SELECT * without LIMIT'), {
    target: { value: 'false' },
  });
  await waitFor(() =>
    expect(saved.at(-1)?.listeners[3]).toEqual({ slowQueryMs: 800, selectStar: false }),
  );

  await fireEvent.change(screen.getByLabelText('Override: SELECT * without LIMIT'), {
    target: { value: 'global' },
  });
  await waitFor(() => expect(saved.at(-1)?.listeners[3]).toEqual({ slowQueryMs: 800 }));

  await fireEvent.input(screen.getByLabelText('Table'), {
    target: { value: ' schema_migrations ' },
  });
  await fireEvent.click(screen.getByRole('button', { name: 'Exclude' }));
  await waitFor(() =>
    expect(saved.at(-1)?.exclusions).toEqual([{ rule: 'select_star', table: 'schema_migrations' }]),
  );
  await fireEvent.click(screen.getByRole('button', { name: /^Remove/ }));
  await waitFor(() => expect(saved.at(-1)?.exclusions).toEqual([]));
});
