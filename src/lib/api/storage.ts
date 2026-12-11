import { invoke } from '@tauri-apps/api/core';

export type Retention = { maxAgeDays: number | null; maxBytes: number | null };

export type Usage = { bytes: number; queries: number };

export type Storage = { path: string; retention: Retention; usage: Usage };

export type Pruned = { queries: number };

export const storageApi = {
  storage: () => invoke<Storage>('storage'),
  setRetention: (retention: Retention) => invoke<Pruned>('set_retention', { retention }),
  pruneCaptures: () => invoke<Pruned>('prune_captures'),
  clearCaptures: () => invoke<void>('clear_captures'),
};
