import { call } from './transport.svelte';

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

export type TrendFilter = StatsFilter & { fingerprints?: string[]; points?: number };

export type TrendPoint = { calls: number; totalUs: number; p95Us: number };

export type Trends = {
  fromMs: number;
  bucketMs: number;
  shapes: { fingerprint: string; points: TrendPoint[] }[];
};

export type StatsChange = {
  fingerprint: string;
  before: QueryStats | null;
  after: QueryStats | null;
  extraUs: number;
};

export type TagStats = {
  value: string;
  calls: number;
  totalUs: number;
  meanUs: number;
  p95Us: number;
  maxUs: number;
  errors: number;
  shapes: number;
  lastSeenMs: number;
};

export const statsApi = {
  queryStats: (filter: StatsFilter) => call<QueryStats[]>('query_stats', { filter }),
  queryTrends: (filter: TrendFilter) => call<Trends>('query_trends', { filter }),
  compareStats: (before: StatsFilter, after: StatsFilter) =>
    call<StatsChange[]>('compare_stats', { before, after }),
  tagKeys: () => call<string[]>('tag_keys'),
  tagStats: (filter: StatsFilter, key: string) => call<TagStats[]>('tag_stats', { filter, key }),
};
