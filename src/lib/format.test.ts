import { expect, test } from 'vitest';
import { formatBytes, formatCount, formatCost, formatDuration, formatTime } from './format';

test('formatBytes picks a readable unit', () => {
  expect(formatBytes(0)).toBe('0 B');
  expect(formatBytes(1536)).toBe('1.5 KB');
  expect(formatBytes(10 * 1024 ** 3)).toBe('10 GB');
  expect(formatBytes(1.8 * 1024 ** 3)).toBe('1.8 GB');
});

test('formatCount groups thousands', () => {
  expect(formatCount(1234567)).toBe('1,234,567');
});

test('formatDuration scales from microseconds to seconds', () => {
  expect(formatDuration(450)).toBe('0.45 ms');
  expect(formatDuration(4_520)).toBe('4.5 ms');
  expect(formatDuration(212_000)).toBe('212 ms');
  expect(formatDuration(6_007_542)).toBe('6.01 s');
});

test('formatTime shows local time with milliseconds', () => {
  expect(formatTime(new Date(2026, 11, 9, 8, 5, 3, 42).getTime())).toBe('08:05:03.042');
});

test('formatCost keeps the fractions of a small cost', () => {
  expect(formatCost(0.0032831)).toBe('0.0033');
  expect(formatCost(0.417)).toBe('0.42');
  expect(formatCost(9)).toBe('9');
  expect(formatCost(1234.6)).toBe('1235');
  expect(formatCost(null)).toBe('–');
});
