import { format } from 'sql-formatter';

export function prettySql(sql: string): string {
  try {
    return format(sql, { language: 'postgresql', keywordCase: 'preserve' });
  } catch {
    return sql;
  }
}
