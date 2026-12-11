import type { QueryFilter, QueryRecord, Tag } from './api';

function matchesTag(t: Tag, spec: string): boolean {
  const at = spec.indexOf('=');
  return at < 0 ? t.key === spec : t.key === spec.slice(0, at) && t.value === spec.slice(at + 1);
}

/** The client-side twin of the store's filter, for queries that arrive live. */
export function matches(q: QueryRecord, f: QueryFilter): boolean {
  if (f.after !== undefined && q.id <= f.after) return false;
  if (f.text && !q.sql.toLowerCase().includes(f.text.toLowerCase())) return false;
  if (f.listener !== undefined && q.listener !== f.listener) return false;
  if (f.connection !== undefined && q.connection !== f.connection) return false;
  if (f.status === 'ok' && q.error) return false;
  if (f.status === 'error' && !q.error) return false;
  if ((f.issuesOnly || f.rule) && !q.issues.some((i) => !f.rule || i.rule === f.rule)) return false;
  if (f.fingerprint !== undefined && q.fingerprint !== f.fingerprint) return false;
  if (f.tag && !q.tags.some((t) => matchesTag(t, f.tag!))) return false;
  if (f.minDurationUs !== undefined && q.durationUs < f.minDurationUs) return false;
  return true;
}
