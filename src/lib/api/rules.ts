import { call } from './transport.svelte';

export type Rule =
  | 'slow_query'
  | 'n_plus_one'
  | 'select_star'
  | 'long_transaction'
  | 'unbounded_result'
  | 'unknown_traffic'
  | 'write_without_where'
  | 'leading_wildcard_like'
  | 'limit_without_order'
  | 'deep_offset'
  | 'large_in_list'
  | 'order_by_random'
  | 'cartesian_join'
  | 'not_in_subquery'
  | 'inlined_literals'
  | 'repeated_query'
  | 'repeated_prepare'
  | 'repeated_count'
  | 'full_scan'
  | 'bad_estimate'
  | 'plan_problem'
  | 'plan_regressed'
  | 'blocked_by_lock'
  | 'idle_in_transaction'
  | 'chatty_transaction'
  | 'connection_churn'
  | 'too_many_connections'
  | 'error_spike'
  | 'lock_conflict';

export type Issue = { rule: Rule; detail: string };

export type IssueGroup = {
  rule: Rule;
  fingerprint: string;
  count: number;
  lastSeenMs: number;
  latestQuery: number;
  detail: string;
  firstQuery: number | null;
  lastQuery: number | null;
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
  deepOffset: boolean;
  deepOffsetRows: number;
  largeInList: boolean;
  largeInListItems: number;
  largeInListParams: number;
  orderByRandom: boolean;
  cartesianJoin: boolean;
  notInSubquery: boolean;
  inlinedLiterals: boolean;
  repeatedQuery: boolean;
  repeatedQueryCount: number;
  repeatedQueryWindowMs: number;
  repeatedPrepare: boolean;
  repeatedPrepareCount: number;
  repeatedPrepareWindowMs: number;
  repeatedCount: boolean;
  repeatedCountTimes: number;
  repeatedCountWindowMs: number;
  idleInTransaction: boolean;
  chattyTransaction: boolean;
  chattyTransactionStatements: number;
  connectionChurn: boolean;
  connectionChurnCount: number;
  connectionChurnWindowMs: number;
  connectionChurnQueries: number;
  tooManyConnections: boolean;
  maxConnectionsPerClient: number;
  errorSpike: boolean;
  errorSpikeCount: number;
  errorSpikeWindowMs: number;
  lockConflict: boolean;
};

export const rulesApi = {
  rules: () => call<Rules>('rules'),
  setRules: (rules: Rules) => call<void>('set_rules', { rules }),
  recheck: (fromMs: number, toMs: number) => call<Rechecked>('recheck', { fromMs, toMs }),
  issueGroups: () => call<IssueGroup[]>('issue_groups'),
};
