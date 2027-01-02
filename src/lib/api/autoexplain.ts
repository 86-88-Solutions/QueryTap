import { call } from './transport.svelte';
import type { Plan } from './explain';

export type AutoExplain = {
  enabled: boolean;
  user: string;
  database: string;
  analyze: boolean;
  buffers?: boolean;
};

export const autoExplainApi = {
  autoExplain: (listener: number) =>
    call<AutoExplain & { hasPassword: boolean; lockError?: string | null }>('auto_explain', {
      listener,
    }),
  setAutoExplain: (listener: number, config: AutoExplain, password: string | null) =>
    call<void>('set_auto_explain', { listener, config, password }),
  queryPlan: (id: number) => call<Plan | null>('query_plan', { id }),
};
