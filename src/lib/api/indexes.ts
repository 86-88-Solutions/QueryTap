import { call } from './transport.svelte';

export type ExistingIndex = { name: string; columns: string[] };

export type IndexAdvice = {
  schema: string | null;
  table: string;
  columns: string[];
  sql: string;
  /** Slowest total first. */
  shapes: { fingerprint: string; calls: number; totalUs: number }[];
  totalUs: number;
  overlapping: ExistingIndex | null;
  coveredBy: ExistingIndex | null;
};

export type IndexReport = {
  suggestions: IndexAdvice[];
  covered: IndexAdvice[];
  checked: boolean;
  checkError: string | null;
};

export const indexesApi = {
  indexSuggestions: (listener: number) => call<IndexReport>('index_suggestions', { listener }),
};
