import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { afterEach, expect, it } from 'vitest';
import { setLanguage } from '@/i18n';
import { dayTime, formatClock, formatDate, formatDateTime, formatTime, prettyDate, prettyDateTime } from './time';

const now = new Date(2026, 4, 20, 15, 0).getTime();
afterEach(() => setLanguage('en'));

it('一小时内说过去多久，今天、昨天只写时刻，更早带上日期', () => {
  expect(prettyDateTime(now - 10_000, now)).toBe('Moments ago');
  expect(prettyDateTime(now - 60_000, now)).toBe('A minute ago');
  expect(prettyDateTime(now - 59 * 60_000, now)).toBe('59 minutes ago');
  expect(prettyDateTime(now - 3 * 3_600_000, now)).toMatch(/^Today /);
  const late = new Date(2026, 4, 19, 0, 1).getTime();
  expect(prettyDateTime(late, now)).toBe(`Yesterday ${formatTime(late)}`);
  const old = new Date(2026, 4, 18, 23, 59).getTime();
  expect(prettyDateTime(old, now)).toBe(formatDateTime(old));
  expect([late, old].map((t) => prettyDate(t, now))).toEqual(['Yesterday', formatDate(old)]);
});

it('用作标题的不写过去多久；还没到的时刻写全', () => {
  expect(dayTime(now - 60_000, now)).toBe(`Today ${formatTime(now - 60_000)}`);
  expect(dayTime(now + 3_600_000, now)).toBe(formatDateTime(now + 3_600_000));
});

it('中文界面用中文的写法', () => {
  setLanguage('zh');
  const t = new Date(2026, 4, 3, 9, 5, 7).getTime();
  expect([formatDateTime(t), formatClock(t)]).toEqual(['2026/5/3 09:05', '09:05:07']);
  expect(dayTime(t, t + 1000)).toBe('今天 09:05');
});

it('日期与时间只有这一种写法', () => {
  const files = readdirSync('src', { recursive: true, encoding: 'utf8' }).filter((f) => /\.tsx?$/.test(f) && !/\.test\.|demo/.test(f));
  const own = files.filter((f) => /DateTimeFormat|toLocale(Date|Time)String/.test(readFileSync(join('src', f), 'utf8'))).map((f) => f.replaceAll('\\', '/'));
  expect(own).toEqual(['ui/time.ts']);
});
