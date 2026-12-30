/** 控制台文本：把带转义符的输出变成纯文本与样式区间，处理回车覆盖、退格与清行。 */

export interface Span {
  from: number;
  to: number;
  cls: string;
}

export interface Update {
  /** 从这个位置（全文坐标）起替换到末尾。 */
  from: number;
  text: string;
  /** 全文坐标。 */
  spans: Span[];
}

interface Style {
  fg: string;
  bg: string;
  bold: boolean;
  dim: boolean;
  italic: boolean;
  underline: boolean;
  inverse: boolean;
}

const PLAIN: Style = { fg: '', bg: '', bold: false, dim: false, italic: false, underline: false, inverse: false };

/** 256 色归到 16 色或灰阶：控制台要跟随主题，精确颜色反而看不清。 */
function color256(n: number): string {
  if (n < 16) return String(n);
  if (n >= 232) return n < 244 ? '8' : '7';
  const v = n - 16;
  return rgb(((v / 36) | 0) * 51, (((v / 6) | 0) % 6) * 51, (v % 6) * 51);
}
function rgb(r: number, g: number, b: number): string {
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  if (max - min < 40) return max < 60 ? '0' : max < 160 ? '8' : '7';
  const mid = (max + min) / 2;
  return String((r > mid ? 1 : 0) | (g > mid ? 2 : 0) | (b > mid ? 4 : 0) | (max > 200 ? 8 : 0));
}

function classOf(s: Style): string {
  const [fg, bg] = s.inverse ? [s.bg || 'inv', s.fg || 'inv'] : [s.fg, s.bg];
  return [fg && `an-f${fg}`, bg && `an-b${bg}`, s.bold && 'an-bold', s.dim && 'an-dim', s.italic && 'an-italic', s.underline && 'an-underline'].filter(Boolean).join(' ');
}

const MAX_LINE = 20_000;

/** 每个控制台一个。只有最后一行会被改写，之前的内容不再变化。 */
export class AnsiText {
  /** 最后一行开头在全文中的位置。 */
  private start = 0;
  private line = '';
  private marks: Span[] = [];
  private column = 0;
  private style: Style = PLAIN;
  /** 被切断的转义序列。 */
  private held = '';

  /** base：该输出流的底色类名，例如标准错误为红色；程序自己指定了颜色时不用。 */
  feed(chunk: string, base = ''): Update {
    const from = this.start;
    let done = '';
    const spans: Span[] = [];
    const text = this.held + chunk;
    this.held = '';
    let i = 0;
    const put = (s: string) => {
      if (!s) return;
      const own = classOf(this.style);
      const cls = this.style.fg ? own : [base, own].filter(Boolean).join(' ');
      const end = this.column + s.length;
      if (this.column < this.line.length) this.marks = cut(this.marks, this.column, end);
      this.line = this.line.slice(0, this.column).padEnd(this.column) + s + this.line.slice(end);
      if (cls) {
        const last = this.marks[this.marks.length - 1];
        if (last && last.to === this.column && last.cls === cls) last.to = end;
        else this.marks.push({ from: this.column, to: end, cls });
      }
      this.column = end;
    };
    const newline = () => {
      const at = this.start;
      for (const m of this.marks) spans.push({ from: at + m.from, to: at + m.to, cls: m.cls });
      done += `${this.line}\n`;
      this.start += this.line.length + 1;
      this.line = '';
      this.marks = [];
      this.column = 0;
    };
    let stop = -1;
    while (i < text.length) {
      if (stop < i) stop = nextControl(text, i);
      // 一直不换行的输出按段放，超长就断行，免得一行长到编辑器画不动。
      const next = Math.min(stop, i + MAX_LINE);
      put(text.slice(i, next));
      if (this.line.length > MAX_LINE) newline();
      if (next >= text.length) break;
      i = next;
      if (next < stop) continue;
      const c = text[i];
      if (c === '\n') {
        newline();
        i++;
      } else if (c === '\r') {
        if (i + 1 >= text.length) {
          // 可能是被切开的 CRLF，等下一段再决定。
          this.held = c;
          break;
        }
        if (text[i + 1] !== '\n') this.column = 0;
        i++;
      } else if (c === '\b') {
        this.column = Math.max(0, this.column - 1);
        i++;
      } else if (c === '\x1b') {
        const end = this.escape(text, i);
        if (end < 0) {
          this.held = text.slice(i);
          break;
        }
        i = end;
      } else i++;
    }
    for (const m of this.marks) spans.push({ from: this.start + m.from, to: this.start + m.to, cls: m.cls });
    return { from, text: done + this.line, spans };
  }

  /** 文本开头被裁掉若干字符之后调用。 */
  shift(removed: number) {
    this.start -= removed;
  }

  /** 返回序列之后的位置；不完整时返回 -1。 */
  private escape(t: string, i: number): number {
    const kind = t[i + 1];
    if (kind === undefined) return -1;
    if (kind === ']') {
      // 设置标题、超链接等：整段略去，以 BEL 或 ESC \ 结束。
      const bel = t.indexOf('\x07', i);
      const st = t.indexOf('\x1b\\', i + 2);
      const end = bel < 0 ? (st < 0 ? -1 : st + 2) : st < 0 || bel < st ? bel + 1 : st + 2;
      return end < 0 && t.length - i > 4096 ? t.length : end;
    }
    if (kind !== '[') return i + 2;
    let j = i + 2;
    while (j < t.length && /[0-9;?:<=>!]/.test(t[j])) j++;
    if (j >= t.length) return j - i > 64 ? j : -1;
    const args = t.slice(i + 2, j);
    if (t[j] === 'm') this.sgr(args);
    else if (t[j] === 'K') {
      const mode = args || '0';
      if (mode === '2') {
        this.line = '';
        this.marks = [];
      } else if (mode === '0') {
        this.line = this.line.slice(0, this.column);
        this.marks = cut(this.marks, this.column, Infinity);
      }
    } else if (t[j] === 'G') this.column = Math.max(0, (Number(args) || 1) - 1);
    else if (t[j] === 'C') this.column += Number(args) || 1;
    else if (t[j] === 'D') this.column = Math.max(0, this.column - (Number(args) || 1));
    return j + 1;
  }

  private sgr(args: string) {
    const p = args.split(/[;:]/).map(Number);
    const s = { ...this.style };
    for (let k = 0; k < p.length; k++) {
      const n = p[k];
      if (n === 0) Object.assign(s, PLAIN);
      else if (n === 1) s.bold = true;
      else if (n === 2) s.dim = true;
      else if (n === 3) s.italic = true;
      else if (n === 4) s.underline = true;
      else if (n === 7) s.inverse = true;
      else if (n === 22) s.bold = s.dim = false;
      else if (n === 23) s.italic = false;
      else if (n === 24) s.underline = false;
      else if (n === 27) s.inverse = false;
      else if (n === 39) s.fg = '';
      else if (n === 49) s.bg = '';
      else if (n === 38 || n === 48) {
        const c = p[k + 1] === 5 ? color256(p[k + 2]) : p[k + 1] === 2 ? rgb(p[k + 2], p[k + 3], p[k + 4]) : '';
        k += p[k + 1] === 5 ? 2 : 4;
        if (n === 38) s.fg = c;
        else s.bg = c;
      } else if (n >= 30 && n <= 37) s.fg = String(n - 30);
      else if (n >= 90 && n <= 97) s.fg = String(n - 82);
      else if (n >= 40 && n <= 47) s.bg = String(n - 40);
      else if (n >= 100 && n <= 107) s.bg = String(n - 92);
    }
    this.style = s;
  }
}

const CONTROL = /[\x00-\x08\x0a-\x1f\x7f]/g;
function nextControl(t: string, from: number): number {
  CONTROL.lastIndex = from;
  const m = CONTROL.exec(t);
  return m ? m.index : t.length;
}

/** 去掉 [from, to) 上的样式。 */
function cut(marks: Span[], from: number, to: number): Span[] {
  const out: Span[] = [];
  for (const m of marks) {
    if (m.to <= from || m.from >= to) out.push(m);
    else {
      if (m.from < from) out.push({ ...m, to: from });
      if (m.to > to) out.push({ ...m, from: to });
    }
  }
  return out;
}
