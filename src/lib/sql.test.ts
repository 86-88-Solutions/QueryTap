import { expect, test } from 'vitest';
import { prettySql } from './sql';

test('formats each engine in its own syntax', () => {
  expect(prettySql('select $1::int')).toBe('select\n  $1::int');
  expect(prettySql('select `a` from t where b = ?', 'mysql')).toBe(
    'select\n  `a`\nfrom\n  t\nwhere\n  b = ?',
  );
  expect(prettySql('select top 5 [id] from [dbo].[t] where a = @id', 'sqlserver')).toBe(
    'select\n  top 5 [id]\nfrom\n  [dbo].[t]\nwhere\n  a = @id',
  );
});

test('leaves text it cannot parse alone', () => {
  expect(prettySql("select 'open")).toBe("select 'open");
});
