import { expect, test } from 'vitest';
import { formatBytes, formatCount } from './format';

test('formatBytes picks a readable unit', () => {
  expect(formatBytes(0)).toBe('0 B');
  expect(formatBytes(1536)).toBe('1.5 KB');
  expect(formatBytes(10 * 1024 ** 3)).toBe('10 GB');
  expect(formatBytes(1.8 * 1024 ** 3)).toBe('1.8 GB');
});

test('formatCount groups thousands', () => {
  expect(formatCount(1234567)).toBe('1,234,567');
});
