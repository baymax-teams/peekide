import { expect, it } from 'vitest';
import { AnsiText } from './ansi';

/** 依次喂入，返回最终文本与样式（按文本片段）。 */
function run(...parts: (string | [string, string])[]) {
  const a = new AnsiText();
  let text = '';
  let spans: { from: number; to: number; cls: string }[] = [];
  for (const p of parts) {
    const u = typeof p === 'string' ? a.feed(p) : a.feed(p[0], p[1]);
    text = text.slice(0, u.from) + u.text;
    spans = [...spans.filter((s) => s.to <= u.from), ...u.spans];
  }
  return { text, marks: spans.map((s) => [text.slice(s.from, s.to), s.cls]) };
}

it('颜色与复位，样式跨越多段', () => {
  expect(run('a \x1b[31mred', ' more\x1b[0m b\n\x1b[1;92mok\x1b[m')).toEqual({ text: 'a red more b\nok', marks: [['red more', 'an-f1'], ['ok', 'an-f10 an-bold']] });
  expect(run('\x1b[38;5;196mx\x1b[48;2;0;0;200my\x1b[39;49mz').marks).toEqual([['x', 'an-f9'], ['y', 'an-f9 an-b4']]);
  expect(run('\x1b[7minv\x1b[27m').marks).toEqual([['inv', 'an-finv an-binv']]);
});

it('一直不换行的输出按段断开，不会拼成一行几百万字', () => {
  const { text } = run('x'.repeat(70_000), 'y'.repeat(10));
  expect(text.replace(/\n/g, '')).toBe('x'.repeat(70_000) + 'y'.repeat(10));
  expect(Math.max(...text.split('\n').map((l) => l.length))).toBeLessThanOrEqual(40_000);
  // 正好一段长、紧跟着换行，不多出空行。
  expect(run(`${'z'.repeat(20_000)}\nend`).text).toBe(`${'z'.repeat(20_000)}\nend`);
});

it('标准错误整体着色，程序自己的颜色优先', () => {
  expect(run('out\n', ['err \x1b[32mok\x1b[0m\n', 'rc-err'])).toEqual({ text: 'out\nerr ok\n', marks: [['err ', 'rc-err'], ['ok', 'an-f2']] });
});

it('回车覆盖同一行，CRLF 被切开也不受影响', () => {
  expect(run('10%\r20%\r', '100%\nnext').text).toBe('100%\nnext');
  expect(run('abcdef\rXY').text).toBe('XYcdef');
  expect(run('abcdef\r\x1b[KXY\r', '\nz').text).toBe('XY\nz');
  expect(run('a\r\nb\r', '\nc').text).toBe('a\nb\nc');
  expect(run('\x1b[31mabc\x1b[0m\rx').marks).toEqual([['bc', 'an-f1']]);
});

it('不完整的转义序列等下一段；标题与超链接略去', () => {
  expect(run('a\x1b', '[3', '1mb\x1b]0;title', '\x07c').text).toBe('abc');
  expect(run('\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\').text).toBe('link');
  expect(run('\x1b[2J\x1b[?25lx\x07y\bz').text).toBe('xz');
});
