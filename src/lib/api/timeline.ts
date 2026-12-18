import { call } from './transport.svelte';

export type TimelineFilter = {
  listener?: number;
  fromMs: number;
  toMs: number;
  user?: string;
  application?: string;
  tag?: string;
};

export type Lane = {
  connection: number;
  listener: number;
  client: string;
  user: string | null;
  database: string | null;
  applicationName: string | null;
  openedAtMs: number;
  closedAtMs: number | null;
};

/** One entry per query in each column, in start order. */
export type Bars = {
  id: number[];
  connection: number[];
  startedAtMs: number[];
  durationUs: number[];
  kind: number[];
  error: boolean[];
  issues: number[];
};

export type TxnSpan = {
  connection: number;
  startMs: number;
  endMs: number | null;
  rolledBack: boolean;
};

export type LockWait = {
  query: number;
  connection: number;
  blockingConnection: number;
  startMs: number;
  endMs: number;
};

export type Marker = { atMs: number; kind: string; detail: string; query: number };

export type Timeline = {
  lanes: Lane[];
  kinds: string[];
  queries: Bars;
  transactions: TxnSpan[];
  waits: LockWait[];
  markers: Marker[];
  truncated: boolean;
};

export const timelineApi = {
  timeline: (filter: TimelineFilter) => call<Timeline>('timeline', { filter }),
};
