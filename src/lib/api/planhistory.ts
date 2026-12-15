import { call } from './transport.svelte';
import type { Plan } from './explain';

export type PlanEntry = {
  id: number;
  atMs: number;
  cost: number | null;
  worse: boolean;
  reason: string | null;
};

export const planHistoryApi = {
  planHistory: (query: number) => call<PlanEntry[]>('plan_history', { query }),
  historyPlan: (id: number) => call<Plan | null>('history_plan', { id }),
};
