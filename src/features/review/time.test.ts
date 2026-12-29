import { expect, it } from 'vitest';
import { setLanguage } from '@/i18n';
import { formatDateTime } from './time';

it('今天只写时刻，今年的写日期，往年的带年份', () => {
  setLanguage('zh');
  const now = new Date(2026, 11, 29, 12).getTime();
  expect(formatDateTime(new Date(2026, 11, 29, 9, 5).getTime(), now)).toBe('今天 09:05');
  expect(formatDateTime(new Date(2026, 6, 21, 13, 34).getTime(), now)).toBe('7月21日 13:34');
  expect(formatDateTime(new Date(2025, 8, 8, 14, 40).getTime(), now)).toBe('2025年9月8日 14:40');
});
