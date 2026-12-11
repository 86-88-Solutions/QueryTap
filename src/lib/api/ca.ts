import { invoke } from '@tauri-apps/api/core';

export type CaStatus = {
  name: string;
  fingerprint: string;
  expires: number;
  certPath: string;
  trusted: boolean;
};

export type CaExport = { path: string; password: string | null };

export const caApi = {
  caStatus: () => invoke<CaStatus | null>('ca_status'),
  regenerateCa: () => invoke<CaStatus>('regenerate_ca'),
  exportCa: (format: 'pem' | 'jks') => invoke<CaExport>('export_ca', { format }),
  trustCa: () => invoke<void>('trust_ca'),
  untrustCa: () => invoke<void>('untrust_ca'),
};
