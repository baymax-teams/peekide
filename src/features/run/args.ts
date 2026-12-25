/** 参数列表与一行文本之间的转换。配置里存数组，界面上按命令行的写法编辑。 */

/** 按空白拆分；双引号内的空白保留，`\"` 为引号本身。 */
export function splitArgs(s: string): string[] {
  const out: string[] = [];
  let cur = '';
  let quoted = false;
  let any = false;
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (c === '\\' && s[i + 1] === '"') cur += s[++i];
    else if (c === '"') {
      quoted = !quoted;
      any = true;
    } else if (/\s/.test(c) && !quoted) {
      if (any || cur) out.push(cur);
      cur = '';
      any = false;
    } else cur += c;
  }
  if (any || cur) out.push(cur);
  return out;
}

export const joinArgs = (list: readonly string[] | undefined): string => (list ?? []).map((a) => (a === '' || /[\s"]/.test(a) ? `"${a.replace(/"/g, '\\"')}"` : a)).join(' ');

/** 环境变量：每行一个 `名称=值`。 */
export function parseEnv(text: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const l of text.split('\n')) {
    const at = l.indexOf('=');
    if (at > 0 && !l.trimStart().startsWith('#')) out[l.slice(0, at).trim()] = l.slice(at + 1).replace(/\r$/, '');
  }
  return out;
}
export const envText = (env: Record<string, string> | undefined): string => Object.entries(env ?? {}).map(([k, v]) => `${k}=${v}`).join('\n');

const SECRET = /(pass(word|wd)?|secret|token|api_?key|access_?key|private_?key|credential)/i;
/** 名称看起来是密钥、值又是直接写出来的（而不是引用变量）。 */
export const secretNames = (env: Record<string, string> | undefined): string[] => Object.entries(env ?? {}).filter(([k, v]) => SECRET.test(k) && v && !/^\$\{env:/.test(v)).map(([k]) => k);
