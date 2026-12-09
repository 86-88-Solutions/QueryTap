import type { Rule } from './api';

export const ruleLabel: Record<Rule, string> = {
  slow_query: 'Slow',
  n_plus_one: 'N+1',
  select_star: 'SELECT *',
};

export const ruleTitle: Record<Rule, string> = {
  slow_query: 'Slow query',
  n_plus_one: 'N+1 pattern',
  select_star: 'SELECT * without LIMIT',
};
