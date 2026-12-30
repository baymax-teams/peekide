/** 给人看的日期与时间，全应用都用这里的写法：同一时刻在哪个窗口看都一样。要填进输入框、交给 git 的固定格式不在此列。 */
import { lang, tr } from '@/i18n';

type Kind = 'date' | 'time' | 'clock';
const OPTIONS: Record<Kind, Intl.DateTimeFormatOptions> = { date: { dateStyle: 'short' }, time: { timeStyle: 'short' }, clock: { timeStyle: 'medium' } };
const cache = new Map<string, Intl.DateTimeFormat>();
function format(kind: Kind, ms: number): string {
  // 界面语言与系统语言同类时用系统区域设置，保留用户的日期次序与 12/24 小时制。
  const nav = typeof navigator === 'undefined' ? 'en' : navigator.language;
  const locale = nav.toLowerCase().startsWith(lang()) ? nav : lang() === 'zh' ? 'zh-CN' : 'en-US';
  const key = `${kind} ${locale}`;
  let f = cache.get(key);
  if (!f) cache.set(key, (f = new Intl.DateTimeFormat(locale, OPTIONS[kind])));
  return f.format(ms);
}
export const formatDate = (ms: number) => format('date', ms);
export const formatTime = (ms: number) => format('time', ms);
/** 精确到秒，用在一分钟里会有好几条的地方。 */
export const formatClock = (ms: number) => format('clock', ms);
export const formatDateTime = (ms: number) => `${formatDate(ms)}${lang() === 'zh' ? ' ' : ', '}${formatTime(ms)}`;

const dayStart = (ms: number) => new Date(ms).setHours(0, 0, 0, 0);
/** 今天、昨天用文字，更早的为日期。 */
export function prettyDate(ms: number, now = Date.now()): string {
  const [day, today] = [dayStart(ms), dayStart(now)];
  return day === today ? tr('Today', '今天') : day === dayStart(today - 1) ? tr('Yesterday', '昨天') : formatDate(ms);
}
/** 今天、昨天只写时刻，更早的带上日期。不随时间过去而失效，可以用作标题。 */
export function dayTime(ms: number, now = Date.now()): string {
  return dayStart(ms) >= dayStart(dayStart(now) - 1) && ms <= now ? `${prettyDate(ms, now)} ${formatTime(ms)}` : formatDateTime(ms);
}
const MINUTE = 60_000;
/** 一小时内说过去了多久，其余同 dayTime。 */
export function prettyDateTime(ms: number, now = Date.now()): string {
  const n = Math.round((now - ms) / MINUTE);
  if (now < ms || n > 60) return dayTime(ms, now);
  if (n === 0) return tr('Moments ago', '刚刚');
  return n === 1 ? tr('A minute ago', '1 分钟前') : tr(`${n} minutes ago`, `${n} 分钟前`);
}
