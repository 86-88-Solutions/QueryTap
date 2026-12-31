import { call } from './transport.svelte';
import type { QueryFilter, QueryRecord } from './queries';

export type ExportFormat = 'json' | 'csv' | 'markdown';

export const exportExtension: Record<ExportFormat, string> = {
  json: 'json',
  csv: 'csv',
  markdown: 'md',
};

export const exportApi = {
  /** With a password the file is an AES-256 ZIP named `fileName` plus `.zip`. */
  exportLog: (
    filter: QueryFilter,
    ids: number[],
    format: ExportFormat,
    fileName: string,
    password: string | null = null,
  ) => call<string>('export_log', { filter, ids, format, fileName, password }),
  inlineParams: ({ sql, params, paramNames }: QueryRecord) =>
    call<string>('inline_params', { sql, params, names: paramNames ?? [] }),
};
