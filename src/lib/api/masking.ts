import { invoke } from '@tauri-apps/api/core';

export type MaskMode = 'off' | 'rules' | 'all';

export type MaskConfig = { mode: MaskMode; columns: string[]; patterns: string[] };

export const maskingApi = {
  masking: () => invoke<MaskConfig>('masking'),
  setMasking: (masking: MaskConfig) => invoke<void>('set_masking', { masking }),
};
