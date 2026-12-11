import { invoke } from '@tauri-apps/api/core';
import type { QueryFilter } from './queries';

export type ExportFormat = 'json' | 'csv' | 'markdown';

export const exportExtension: Record<ExportFormat, string> = {
  json: 'json',
  csv: 'csv',
  markdown: 'md',
};

export const exportApi = {
  exportLog: (filter: QueryFilter, ids: number[], format: ExportFormat, fileName: string) =>
    invoke<string>('export_log', { filter, ids, format, fileName }),
  inlineParams: (sql: string, params: (string | null)[]) =>
    invoke<string>('inline_params', { sql, params }),
};
