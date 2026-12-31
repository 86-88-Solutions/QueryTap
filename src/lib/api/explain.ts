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

export type PlanFindingKind =
  | 'full_scan'
  | 'bad_estimate'
  | 'sort_spill'
  | 'hash_batches'
  | 'many_loops'
  | 'filter_drops_rows'
  | 'workers_not_launched'
  | 'subplan_per_row'
  | 'filesort'
  | 'temporary_table'
  | 'join_without_index'
  | 'key_lookup'
  | 'tempdb_spill'
  | 'implicit_conversion';

/** A problem in the plan. `node` is the node's position: root 0, then each child in order. */
export type PlanFinding = {
  kind: PlanFindingKind;
  detail: string;
  suggestion?: string | null;
  node: number;
};

export type Plan = {
  root: PlanNode;
  analyzed: boolean;
  planningMs: number | null;
  executionMs: number | null;
  /** Missing on plans saved before 0.6.0. */
  findings?: PlanFinding[];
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
