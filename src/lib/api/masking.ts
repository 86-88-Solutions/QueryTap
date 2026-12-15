import { call } from './transport.svelte';

export type MaskMode = 'off' | 'rules' | 'all';

export type MaskConfig = { mode: MaskMode; columns: string[]; patterns: string[] };

export const maskingApi = {
  masking: () => call<MaskConfig>('masking'),
  setMasking: (masking: MaskConfig) => call<void>('set_masking', { masking }),
};
