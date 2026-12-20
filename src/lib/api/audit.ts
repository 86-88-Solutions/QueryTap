import { call } from './transport.svelte';

export type AuditEntry = {
  id: number;
  atMs: number;
  actor: string;
  action: string;
  detail: string;
  address: string | null;
};

export type AuditCheck = { checked: number; brokenAt: number | null; unhashed: number };

export type AuditFormat = 'csv' | 'json';

export const auditApi = {
  auditLog: (before: number | null, limit: number, action: string | null) =>
    call<AuditEntry[]>('audit_log', { before, limit, action }),
  auditActions: () => call<string[]>('audit_actions'),
  verifyAudit: () => call<AuditCheck>('verify_audit'),
  exportAudit: (
    action: string | null,
    format: AuditFormat,
    fileName: string,
    password: string | null = null,
  ) => call<string>('export_audit', { action, format, fileName, password }),
};
