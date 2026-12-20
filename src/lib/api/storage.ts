import { call } from './transport.svelte';

export type Retention = {
  maxAgeDays: number | null;
  maxBytes: number | null;
  statsDays: number | null;
  auditDays: number | null;
};

export type Usage = { bytes: number; queries: number };

export type Storage = { path: string; retention: Retention; usage: Usage; encrypted: boolean };

export type Pruned = { queries: number };

export const storageApi = {
  storage: () => call<Storage>('storage'),
  setRetention: (retention: Retention) => call<Pruned>('set_retention', { retention }),
  pruneCaptures: () => call<Pruned>('prune_captures'),
  clearCaptures: () => call<void>('clear_captures'),
};
