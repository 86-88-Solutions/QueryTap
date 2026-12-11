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
        longTransaction: true,
        longTransactionMs: 10000,
        idleInTransactionMs: 5000,
        unboundedResult: true,
        unboundedResultRows: 5000,
        unboundedResultBytes: 4194304,
        unknownTraffic: true,
        writeWithoutWhere: true,
        leadingWildcardLike: true,
        limitWithoutOrder: true,
        deepOffset: true,
        deepOffsetRows: 10000,
        largeInList: true,
        largeInListItems: 200,
        largeInListParams: 1000,
        orderByRandom: true,
        cartesianJoin: true,
        notInSubquery: true,
        inlinedLiterals: false,
        repeatedQuery: true,
        repeatedQueryCount: 3,
        repeatedQueryWindowMs: 1000,
        repeatedPrepare: true,
        repeatedPrepareCount: 5,
        repeatedPrepareWindowMs: 1000,
        repeatedCount: true,
        repeatedCountTimes: 3,
        repeatedCountWindowMs: 10000,
        idleInTransaction: true,
        chattyTransaction: true,
        chattyTransactionStatements: 100,
        connectionChurn: true,
        connectionChurnCount: 20,
        connectionChurnWindowMs: 10000,
        connectionChurnQueries: 5,
        tooManyConnections: true,
        maxConnectionsPerClient: 50,
        errorSpike: true,
        errorSpikeCount: 10,
        errorSpikeWindowMs: 10000,
        lockConflict: true,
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
  await fireEvent.click(screen.getByRole('checkbox', { name: 'ORDER BY random()' }));
  const offset = screen.getByLabelText('OFFSET at least (rows)');
  await fireEvent.input(offset, { target: { value: '500' } });
  await fireEvent.change(offset);
  await waitFor(() =>
    expect(saved.at(-1)).toMatchObject({
      orderByRandom: false,
      deepOffsetRows: 500,
      slowQueryMs: 50,
      selectStar: false,
      limitWithoutOrder: false,
    }),
  );

  const idle = screen.getByLabelText('Idle longer than (ms)');
  await fireEvent.input(idle, { target: { value: '2000' } });
  await fireEvent.change(idle);
  await fireEvent.click(screen.getByRole('checkbox', { name: 'Unknown traffic' }));
  await waitFor(() =>
    expect(saved.at(-1)).toMatchObject({ idleInTransactionMs: 2000, unknownTraffic: false }),
  );

  const statements = screen.getByLabelText('Statements');
  await fireEvent.input(statements, { target: { value: '30' } });
  await fireEvent.change(statements);
  await fireEvent.click(screen.getByRole('checkbox', { name: 'Deadlock or lock conflict' }));
  await waitFor(() =>
    expect(saved.at(-1)).toMatchObject({ chattyTransactionStatements: 30, lockConflict: false }),
  );
});
