import { call } from './transport.svelte';
import type { Rule, Rules } from './rules';

export type RulesOverride = Partial<Record<keyof Rules, boolean | number>>;

export type Exclusion = { rule: Rule; table: string };

export type Tuning = {
  listeners: Record<number, RulesOverride>;
  muted: string[];
  exclusions: Exclusion[];
};

export const tuningApi = {
  tuning: () => call<Tuning>('tuning'),
  setTuning: (tuning: Tuning) => call<void>('set_tuning', { tuning }),
  muteQuery: (fingerprint: string) => call<void>('mute_query', { fingerprint }),
  unmuteQuery: (fingerprint: string) => call<void>('unmute_query', { fingerprint }),
};
