import { invoke } from '@tauri-apps/api/core';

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
  children: PlanNode[];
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
  confirmWrites: boolean;
};

export const explainApi = {
  explainLogin: (connection: number) =>
    invoke<{ user: string; database: string }>('explain_login', { connection }),
  explainWrites: (listener: number, sql: string) =>
    invoke<boolean>('explain_writes', { listener, sql }),
  explainQuery: (request: ExplainRequest) => invoke<Plan>('explain_query', { ...request }),
};
