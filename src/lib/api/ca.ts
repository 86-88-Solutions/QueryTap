import { call } from './transport.svelte';

export type CaStatus = {
  name: string;
  fingerprint: string;
  expires: number;
  certPath: string;
  trusted: boolean;
};

export type CaExport = { path: string; password: string | null };

export const caApi = {
  caStatus: () => call<CaStatus | null>('ca_status'),
  regenerateCa: () => call<CaStatus>('regenerate_ca'),
  exportCa: (format: 'pem' | 'jks') => call<CaExport>('export_ca', { format }),
  trustCa: () => call<void>('trust_ca'),
  untrustCa: () => call<void>('untrust_ca'),
};
