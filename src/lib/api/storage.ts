import { invoke } from '@tauri-apps/api/core';
import type { QueryFilter } from './queries';
import { call } from './transport.svelte';

export type Retention = {
  maxAgeDays: number | null;
  maxBytes: number | null;
  statsDays: number | null;
  /** Local time of the daily compaction, `HH:MM`, or null for off. */
  compactAt?: string | null;
  auditDays: number | null;
};

export type Usage = { bytes: number; queries: number };

export type Storage = { path: string; retention: Retention; usage: Usage; encrypted: boolean };

export type Pruned = { queries: number };

/** What to delete: the queries a Query log filter matches, chosen queries, or everything. */
export type DeleteScope =
  { kind: 'filter'; filter: QueryFilter } | { kind: 'queries'; ids: number[] } | { kind: 'all' };

export type Deleted = { queries: number };

export const storageApi = {
  storage: () => call<Storage>('storage'),
  setRetention: (retention: Retention) => call<Pruned>('set_retention', { retention }),
  pruneCaptures: () => call<Pruned>('prune_captures'),
  clearCaptures: () => call<void>('clear_captures'),
  countDeletable: (scope: DeleteScope) => call<number>('count_deletable', { scope }),
  deleteCaptures: (scope: DeleteScope) => call<Deleted>('delete_captures', { scope }),
  compactStore: () => call<void>('compact_store'),
  /** This computer only: restarts the app, which overwrites the store and makes a new key. */
  wipeAllData: () => invoke<void>('wipe_all_data'),
};
