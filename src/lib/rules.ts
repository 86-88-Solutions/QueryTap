import type { Rule } from './api';

export const ruleLabel: Record<Rule, string> = {
  slow_query: 'Slow',
  n_plus_one: 'N+1',
  select_star: 'SELECT *',
  long_transaction: 'Long txn',
  unbounded_result: 'Unbounded',
  unknown_traffic: 'Unknown',
  write_without_where: 'No WHERE',
  leading_wildcard_like: 'LIKE %',
  limit_without_order: 'No ORDER BY',
  full_scan: 'Full scan',
  bad_estimate: 'Estimate',
};

export const ruleTitle: Record<Rule, string> = {
  slow_query: 'Slow query',
  n_plus_one: 'N+1 pattern',
  select_star: 'SELECT * without LIMIT',
  long_transaction: 'Long open transaction',
  unbounded_result: 'Unbounded result',
  unknown_traffic: 'Unknown traffic',
  write_without_where: 'UPDATE or DELETE without WHERE',
  leading_wildcard_like: 'LIKE with a leading wildcard',
  limit_without_order: 'LIMIT without ORDER BY',
  full_scan: 'Full scan of a big table',
  bad_estimate: 'Row estimate far off',
};
