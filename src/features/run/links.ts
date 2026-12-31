/** 在一行输出里找出网址与源码位置。只做识别，文件是否存在由后端确认。 */

export interface FileLink {
  kind: 'file';
  from: number;
  to: number;
  /** 交给后端定位的名称。 */
  file: string;
  /** 0 起。 */
  line: number;
  /** 来自 JVM 堆栈的一帧。 */
  frame?: boolean;
}
export interface UrlLink {
  kind: 'url';
  from: number;
  to: number;
  url: string;
}
export type Link = FileLink | UrlLink;

const URL = /\bhttps?:\/\/[^\s"'<>`]+/g;
/** at demo.Main$Inner.run(Main.java:42) ；前面可能有类加载器或模块名。 */
const FRAME = /^\s*at (?:[\w.$@-]+\/{1,2})*([\w.$]+)\.[\w$<>]+\(([\w$]+\.(?:java|kt|groovy|scala))(?::(\d+))?\)/;
const PYTHON = /File "([^"<>]+)", line (\d+)/;
/** 编译器：C:/x/Foo.java:[12,34]、src/a.ts(12,5)。 */
const BRACKET = /((?:[A-Za-z]:)?[^\s:"'()[\]<>|*?]+\.[A-Za-z]\w{0,9})(?::\[(\d+),\d+\]|\((\d+),\d+\))/g;
/** 位置在前、所在函数在后，中间空着：`test/cart_test.dart 10:7    main.<fn>`、`package:shop/cart.dart 3:5  Cart.add`。 */
const SPACED = /^\s*(?:package:[\w.]+\/)?((?:[A-Za-z]:[\\/])?[^\s:"'()[\]<>|*?=,;]+\.[A-Za-z]\w{0,9}) (\d+):\d+(?=\s{2}|\s*$)/;
const PLAIN = /((?:[A-Za-z]:[\\/])?[^\s:"'()[\]<>|*?=,;]*\.[A-Za-z]\w{0,9}):(\d+)(?::\d+)?/g;

const isFrameLine = /^\s*at [\w.$<>@/-]+\(.*\)/;
/** 堆栈里的一帧（不论能否定位）。 */
export const isFrame = (line: string) => line.length < 2000 && isFrameLine.test(line);

export function findLinks(line: string): Link[] {
  if (line.length > 4000) return [];
  const f = FRAME.exec(line);
  if (f) {
    if (!f[3]) return [];
    const dir = f[1].split('.').slice(0, -1).join('/');
    const at = line.indexOf('(', f.index) + 1;
    return [{ kind: 'file', from: at, to: at + f[2].length + 1 + f[3].length, file: dir ? `${dir}/${f[2]}` : f[2], line: Number(f[3]) - 1, frame: true }];
  }
  const out: Link[] = [];
  const free = (from: number, to: number) => out.every((l) => l.to <= from || l.from >= to);
  for (const m of line.matchAll(URL)) {
    // 句末的标点、成对的右括号不属于网址。
    let url = m[0].replace(/[.,;:!?。，；：！？]+$/, '');
    const count = (c: string) => url.split(c).length;
    for (const [open, close] of ['()', '[]', '{}']) while (url.endsWith(close) && count(close) > count(open)) url = url.slice(0, -1);
    out.push({ kind: 'url', from: m.index, to: m.index + url.length, url });
  }
  const py = PYTHON.exec(line);
  if (py) out.push({ kind: 'file', from: py.index + 6, to: py.index + 6 + py[1].length, file: py[1], line: Number(py[2]) - 1 });
  const spaced = SPACED.exec(line);
  if (spaced) {
    const at = line.indexOf(spaced[1]);
    // 包里的路径从 lib 算起；别的包不在项目里，后端找不到就不会变成链接。
    out.push({ kind: 'file', from: at, to: spaced[0].length, file: spaced[0].trimStart().startsWith('package:') ? `lib/${spaced[1]}` : spaced[1], line: Number(spaced[2]) - 1 });
  }
  for (const m of line.matchAll(BRACKET)) if (free(m.index, m.index + m[0].length)) out.push({ kind: 'file', from: m.index, to: m.index + m[0].length, file: m[1], line: Number(m[2] ?? m[3]) - 1 });
  for (const m of line.matchAll(PLAIN)) if (free(m.index, m.index + m[0].length)) out.push({ kind: 'file', from: m.index, to: m.index + m[0].length, file: m[1], line: Number(m[2]) - 1 });
  return out.sort((a, b) => a.from - b.from);
}

export interface FoldRange {
  /** 行号，1 起，含两端。 */
  first: number;
  last: number;
}

/**
 * 连续的框架内部调用折叠起来，只露出自己的代码。
 * own：该帧属于项目；min：少于这么多行不值得折叠。第一帧总是保留，它说明异常从哪里抛出。
 */
export function foldFrames(lines: readonly string[], firstLine: number, own: (line: string) => boolean, min = 3): FoldRange[] {
  const out: FoldRange[] = [];
  let start = -1;
  let inside = false;
  const flush = (end: number) => {
    if (start >= 0 && end - start >= min) out.push({ first: firstLine + start, last: firstLine + end - 1 });
    start = -1;
  };
  for (let i = 0; i <= lines.length; i++) {
    const frame = i < lines.length && isFrame(lines[i]);
    if (!frame) {
      flush(i);
      inside = false;
      continue;
    }
    if (!inside) {
      inside = true;
      continue;
    }
    if (own(lines[i])) flush(i);
    else if (start < 0) start = i;
  }
  return out;
}
