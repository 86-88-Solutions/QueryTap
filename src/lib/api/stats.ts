import { invoke } from '@tauri-apps/api/core';

export type StatsFilter = { listener?: number; fromMs?: number; toMs?: number };

export type QueryStats = {
  fingerprint: string;
  calls: number;
  totalUs: number;
  meanUs: number;
  p95Us: number;
  maxUs: number;
  rows: number;
  errors: number;
  lastSeenMs: number;
};

export const statsApi = {
  queryStats: (filter: StatsFilter) => invoke<QueryStats[]>('query_stats', { filter }),
};
