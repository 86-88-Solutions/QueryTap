import { invoke } from '@tauri-apps/api/core';
import type { Issue, Rule } from './rules';

export type DbError = { severity: string; code: string; message: string };

export type QueryResponse = {
  columns: string[];
  rows: (string | null)[][];
  truncated: boolean;
};

export type Tag = { key: string; value: string };

export type QueryRecord = {
  id: number;
  listener: number;
  connection: number;
  startedAtMs: number;
  durationUs: number;
  sql: string;
  params: (string | null)[];
  rows: number | null;
  response: QueryResponse | null;
  command: string | null;
  error: DbError | null;
  protocol: 'simple' | 'extended';
  fingerprint: string;
  issues: Issue[];
  tags: Tag[];
};

export type QueryFilter = {
  text?: string;
  listener?: number;
  connection?: number;
  status?: 'ok' | 'error';
  minDurationUs?: number;
  issuesOnly?: boolean;
  rule?: Rule;
  fingerprint?: string;
  /** `key` or `key=value`. */
  tag?: string;
  before?: number;
  after?: number;
  limit?: number;
};

export const queriesApi = {
  queries: (filter: QueryFilter) => invoke<QueryRecord[]>('queries', { filter }),
};
