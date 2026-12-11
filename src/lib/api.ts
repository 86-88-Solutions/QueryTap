import { invoke } from '@tauri-apps/api/core';

export type Retention = { maxAgeDays: number | null; maxBytes: number | null };
export type Usage = { bytes: number; queries: number };
export type Storage = { path: string; retention: Retention; usage: Usage };
export type Pruned = { queries: number };

export type CaptureLevel = 'statements' | 'parameters' | 'responses';
export type MaskMode = 'off' | 'rules' | 'all';
export type MaskConfig = { mode: MaskMode; columns: string[]; patterns: string[] };

export type ListenerDef = {
  id: number;
  name: string;
  bindHost: string;
  bindPort: number;
  upstreamHost: string;
  upstreamPort: number;
  autoStart: boolean;
  capture: CaptureLevel;
  tlsMode: 'off' | 'no-verify' | 'verify';
  tlsCaFile: string;
  tlsClientCert: string;
  tlsClientKey: string;
  clientTls: 'off' | 'allow' | 'require';
};
export type ListenerState = 'running' | 'stopped' | 'error';
export type ListenerStatus = ListenerDef & {
  state: ListenerState;
  error: string | null;
  connections: number;
};

export type CaStatus = {
  name: string;
  fingerprint: string;
  expires: number;
  certPath: string;
  trusted: boolean;
};

export type CaExport = { path: string; password: string | null };

export type Rule =
  | 'slow_query'
  | 'n_plus_one'
  | 'select_star'
  | 'long_transaction'
  | 'unbounded_result'
  | 'unknown_traffic'
  | 'write_without_where'
  | 'leading_wildcard_like'
  | 'limit_without_order';
export type Issue = { rule: Rule; detail: string };
export type IssueGroup = {
  rule: Rule;
  fingerprint: string;
  count: number;
  lastSeenMs: number;
  latestQuery: number;
  detail: string;
};
export type RulesOverride = Partial<Record<keyof Rules, boolean | number>>;
export type Exclusion = { rule: Rule; table: string };
export type Tuning = {
  listeners: Record<number, RulesOverride>;
  muted: string[];
  exclusions: Exclusion[];
};
export type Rechecked = { queries: number; issues: number };
export type Rules = {
  slowQuery: boolean;
  slowQueryMs: number;
  nPlusOne: boolean;
  nPlusOneCount: number;
  nPlusOneWindowMs: number;
  selectStar: boolean;
  longTransaction: boolean;
  longTransactionMs: number;
  idleInTransactionMs: number;
  unboundedResult: boolean;
  unboundedResultRows: number;
  unboundedResultBytes: number;
  unknownTraffic: boolean;
  writeWithoutWhere: boolean;
  leadingWildcardLike: boolean;
  limitWithoutOrder: boolean;
};
export type DbError = { severity: string; code: string; message: string };
export type QueryResponse = {
  columns: string[];
  rows: (string | null)[][];
  truncated: boolean;
};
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
  rules: () => invoke<Rules>('rules'),
  setRules: (rules: Rules) => invoke<void>('set_rules', { rules }),
  caStatus: () => invoke<CaStatus | null>('ca_status'),
  regenerateCa: () => invoke<CaStatus>('regenerate_ca'),
  exportCa: (format: 'pem' | 'jks') => invoke<CaExport>('export_ca', { format }),
  trustCa: () => invoke<void>('trust_ca'),
  untrustCa: () => invoke<void>('untrust_ca'),
  tuning: () => invoke<Tuning>('tuning'),
  setTuning: (tuning: Tuning) => invoke<void>('set_tuning', { tuning }),
  muteQuery: (fingerprint: string) => invoke<void>('mute_query', { fingerprint }),
  unmuteQuery: (fingerprint: string) => invoke<void>('unmute_query', { fingerprint }),
  recheck: (fromMs: number, toMs: number) => invoke<Rechecked>('recheck', { fromMs, toMs }),
  masking: () => invoke<MaskConfig>('masking'),
  setMasking: (masking: MaskConfig) => invoke<void>('set_masking', { masking }),
  issueGroups: () => invoke<IssueGroup[]>('issue_groups'),
};
