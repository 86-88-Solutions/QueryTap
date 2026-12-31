import { format, type SqlLanguage } from 'sql-formatter';
import type { Engine } from './api';

const languages: Record<Engine, SqlLanguage> = {
  postgres: 'postgresql',
  mysql: 'mysql',
  sqlserver: 'transactsql',
};

export function prettySql(sql: string, engine: Engine = 'postgres'): string {
  try {
    return format(sql, { language: languages[engine], keywordCase: 'preserve' });
  } catch {
    return sql;
  }
}
