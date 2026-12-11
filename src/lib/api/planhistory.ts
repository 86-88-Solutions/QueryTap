import { invoke } from '@tauri-apps/api/core';
import type { Plan } from './explain';

export type PlanEntry = {
  id: number;
  atMs: number;
  cost: number | null;
  worse: boolean;
  reason: string | null;
};

export const planHistoryApi = {
  planHistory: (query: number) => invoke<PlanEntry[]>('plan_history', { query }),
  historyPlan: (id: number) => invoke<Plan | null>('history_plan', { id }),
};
