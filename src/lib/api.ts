import { invoke } from '@tauri-apps/api/core';

export type Retention = { maxAgeDays: number | null; maxBytes: number | null };
export type Usage = { bytes: number; queries: number };
export type Storage = { path: string; retention: Retention; usage: Usage };
export type Pruned = { queries: number };

export type ListenerDef = {
  id: number;
  name: string;
  bindHost: string;
  bindPort: number;
  upstreamHost: string;
  upstreamPort: number;
  autoStart: boolean;
};
export type ListenerState = 'running' | 'stopped' | 'error';
export type ListenerStatus = ListenerDef & {
  state: ListenerState;
  error: string | null;
  connections: number;
};

export type DbError = { severity: string; code: string; message: string };
export type QueryRecord = {
  id: number;
  listener: number;
  connection: number;
  startedAtMs: number;
  durationUs: number;
  sql: string;
  params: (string | null)[];
  rows: number | null;
  command: string | null;
  error: DbError | null;
  protocol: 'simple' | 'extended';
};
export type QueryFilter = {
  text?: string;
  listener?: number;
  connection?: number;
  status?: 'ok' | 'error';
  minDurationUs?: number;
  before?: number;
  after?: number;
  limit?: number;
};

export const api = {
  storage: () => invoke<Storage>('storage'),
  setRetention: (retention: Retention) => invoke<Pruned>('set_retention', { retention }),
  pruneCaptures: () => invoke<Pruned>('prune_captures'),
  clearCaptures: () => invoke<void>('clear_captures'),
  listeners: () => invoke<ListenerStatus[]>('listeners'),
  saveListener: (def: ListenerDef) => invoke<ListenerStatus>('save_listener', { def }),
  deleteListener: (id: number) => invoke<void>('delete_listener', { id }),
  startListener: (id: number) => invoke<void>('start_listener', { id }),
  stopListener: (id: number) => invoke<void>('stop_listener', { id }),
  startAll: () => invoke<void>('start_all'),
  stopAll: () => invoke<void>('stop_all'),
  queries: (filter: QueryFilter) => invoke<QueryRecord[]>('queries', { filter }),
};
