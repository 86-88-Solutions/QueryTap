import { call } from './transport.svelte';

export type MaskMode = 'off' | 'rules' | 'all';

export type MaskPreset =
  'email' | 'card' | 'iban' | 'jwt' | 'cloud_key' | 'phone' | 'us_ssn' | 'uk_nino';

export type MaskMatch =
  | {
      kind: 'column_equals' | 'column_contains' | 'column_regex' | 'value_regex' | 'comment';
      value: string;
    }
  | { kind: 'preset'; value: MaskPreset };

export type MaskAction = 'mask' | 'keep_last4' | 'hash' | 'drop';

export type MaskRule = {
  name: string;
  enabled: boolean;
  match: MaskMatch;
  action: MaskAction;
  /** Listener ids. Empty: all listeners. */
  listeners: number[];
};

export type MaskConfig = { mode: MaskMode; rules: MaskRule[] };

export type MaskTrace = {
  sql: string;
  params: (string | null)[];
  dropped: boolean;
  fired: string[];
};

export type Rewritten = { checked: number; changed: number; dropped: number };

export const presetLabels: Record<MaskPreset, string> = {
  email: 'Email address',
  card: 'Card number',
  iban: 'IBAN',
  jwt: 'JWT',
  cloud_key: 'Cloud access key',
  phone: 'Phone number',
  us_ssn: 'US Social Security number',
  uk_nino: 'UK National Insurance number',
};

export const maskingApi = {
  masking: () => call<MaskConfig>('masking'),
  setMasking: (masking: MaskConfig) => call<void>('set_masking', { masking }),
  testMasking: (
    masking: MaskConfig,
    sql: string,
    params: (string | null)[],
    listener: number | null,
  ) => call<MaskTrace>('test_masking', { masking, sql, params, listener }),
  applyMasking: () => call<Rewritten>('apply_masking'),
};
