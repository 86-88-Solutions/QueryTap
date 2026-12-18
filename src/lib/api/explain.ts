import { call } from './transport.svelte';

export type PlanDetail = { label: string; value: string };

export type PlanNode = {
  kind: string;
  relation: string | null;
  details: PlanDetail[];
  totalCost: number | null;
  rows: number | null;
  actualMs: number | null;
  actualRows: number | null;
  loops: number | null;
  buffers?: Buffers | null;
  children: PlanNode[];
};

export type Buffers = {
  sharedHit: number;
  sharedRead: number;
  sharedDirtied: number;
  sharedWritten: number;
  tempRead: number;
  tempWritten: number;
  ioReadMs: number | null;
  ioWriteMs: number | null;
};

export type Plan = {
  root: PlanNode;
  analyzed: boolean;
  planningMs: number | null;
  executionMs: number | null;
};

export type ExplainRequest = {
  listener: number;
  user: string;
  database: string;
  password: string;
  sql: string;
  analyze: boolean;
  buffers?: boolean;
  confirmWrites: boolean;
};

export const explainApi = {
  explainLogin: (connection: number) =>
    call<{ user: string; database: string }>('explain_login', { connection }),
  explainWrites: (listener: number, sql: string) =>
    call<boolean>('explain_writes', { listener, sql }),
  explainQuery: (request: ExplainRequest) => call<Plan>('explain_query', { ...request }),
};
