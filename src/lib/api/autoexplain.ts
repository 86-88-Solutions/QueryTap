import { invoke } from '@tauri-apps/api/core';
import type { Plan } from './explain';

export type AutoExplain = { enabled: boolean; user: string; database: string; analyze: boolean };

export const autoExplainApi = {
  autoExplain: (listener: number) =>
    invoke<AutoExplain & { hasPassword: boolean }>('auto_explain', { listener }),
  setAutoExplain: (listener: number, config: AutoExplain, password: string | null) =>
    invoke<void>('set_auto_explain', { listener, config, password }),
  queryPlan: (id: number) => invoke<Plan | null>('query_plan', { id }),
};
