import type { QueryFilter, QueryRecord } from './api';

/** The client-side twin of the store's filter, for queries that arrive live. */
export function matches(q: QueryRecord, f: QueryFilter): boolean {
  if (f.after !== undefined && q.id <= f.after) return false;
  if (f.text && !q.sql.toLowerCase().includes(f.text.toLowerCase())) return false;
  if (f.listener !== undefined && q.listener !== f.listener) return false;
  if (f.connection !== undefined && q.connection !== f.connection) return false;
  if (f.status === 'ok' && q.error) return false;
  if (f.status === 'error' && !q.error) return false;
  if (f.minDurationUs !== undefined && q.durationUs < f.minDurationUs) return false;
  return true;
}
