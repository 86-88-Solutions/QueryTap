import type { Rule } from './api';

export const ruleLabel: Record<Rule, string> = {
  slow_query: 'Slow',
  n_plus_one: 'N+1',
  select_star: 'SELECT *',
  write_without_where: 'No WHERE',
  leading_wildcard_like: 'LIKE %',
  limit_without_order: 'No ORDER BY',
};

export const ruleTitle: Record<Rule, string> = {
  slow_query: 'Slow query',
  n_plus_one: 'N+1 pattern',
  select_star: 'SELECT * without LIMIT',
  write_without_where: 'UPDATE or DELETE without WHERE',
  leading_wildcard_like: 'LIKE with a leading wildcard',
  limit_without_order: 'LIMIT without ORDER BY',
};
