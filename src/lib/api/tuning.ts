import { invoke } from '@tauri-apps/api/core';
import type { Rule, Rules } from './rules';

export type RulesOverride = Partial<Record<keyof Rules, boolean | number>>;

export type Exclusion = { rule: Rule; table: string };

export type Tuning = {
  listeners: Record<number, RulesOverride>;
  muted: string[];
  exclusions: Exclusion[];
};

export const tuningApi = {
  tuning: () => invoke<Tuning>('tuning'),
  setTuning: (tuning: Tuning) => invoke<void>('set_tuning', { tuning }),
  muteQuery: (fingerprint: string) => invoke<void>('mute_query', { fingerprint }),
  unmuteQuery: (fingerprint: string) => invoke<void>('unmute_query', { fingerprint }),
};
