import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import type { Rules as RuleSettings } from '../../lib/api';
import Rules from './Rules.svelte';

test('saves rule changes', async () => {
  const saved: RuleSettings[] = [];
  mockIPC((cmd, args) => {
    if (cmd === 'rules') {
      return {
        slowQuery: true,
        slowQueryMs: 200,
        nPlusOne: true,
        nPlusOneCount: 10,
        nPlusOneWindowMs: 1000,
        selectStar: true,
        writeWithoutWhere: true,
        leadingWildcardLike: true,
        limitWithoutOrder: true,
      };
    }
    if (cmd === 'set_rules') saved.push((args as { rules: RuleSettings }).rules);
  });
  render(Rules);
  const limit = await screen.findByLabelText('Slower than (ms)');
  await fireEvent.input(limit, { target: { value: '50' } });
  await fireEvent.change(limit);
  await fireEvent.click(screen.getByRole('checkbox', { name: 'SELECT * without LIMIT' }));
  await fireEvent.click(screen.getByRole('checkbox', { name: 'LIMIT without ORDER BY' }));
  await waitFor(() =>
    expect(saved.at(-1)).toMatchObject({
      slowQueryMs: 50,
      selectStar: false,
      limitWithoutOrder: false,
    }),
  );
});
