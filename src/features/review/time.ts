import { lang, tr } from '@/i18n';

/** 今天只写时刻，其余带上日期。 */
export function formatDateTime(ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const time = d.toLocaleTimeString(lang() === 'zh' ? 'zh-CN' : 'en-US', { hour: '2-digit', minute: '2-digit', hour12: false });
  if (d.toDateString() === new Date(now).toDateString()) return tr(`Today ${time}`, `今天 ${time}`);
  return `${d.toLocaleDateString(lang() === 'zh' ? 'zh-CN' : 'en-US', { month: 'short', day: 'numeric' })} ${time}`;
}
