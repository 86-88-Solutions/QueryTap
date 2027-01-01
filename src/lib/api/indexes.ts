import { call } from './transport.svelte';

export type ExistingIndex = { name: string; columns: string[] };

export type IndexAdvice = {
  schema: string | null;
  table: string;
  columns: string[];
  /** Columns to store without searching by them. SQL Server only. */
  include?: string[];
  sql: string;
  /** Slowest total first. */
  shapes: { fingerprint: string; calls: number; totalUs: number }[];
  totalUs: number;
  overlapping: ExistingIndex | null;
  coveredBy: ExistingIndex | null;
  /** The planner's cost with the index as a HypoPG hypothetical index. */
  whatIf: AdviceWhatIf | null;
};

export type ShapeCost = {
  fingerprint: string;
  before: number | null;
  after: number | null;
  usesIndex: boolean;
  error: string | null;
};

export type AdviceWhatIf = { before: number; after: number; shapes: ShapeCost[] };

export type WhatIfState = 'not_checked' | 'not_postgres' | 'unavailable' | 'checked';

export type IndexReport = {
  suggestions: IndexAdvice[];
  covered: IndexAdvice[];
  checked: boolean;
  checkError: string | null;
  whatIf: WhatIfState;
};

export const indexesApi = {
  indexSuggestions: (listener: number) => call<IndexReport>('index_suggestions', { listener }),
};
